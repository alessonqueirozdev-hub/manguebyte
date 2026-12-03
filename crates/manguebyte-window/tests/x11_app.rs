//! Application windows on X11 against a real server (ADR 0028, part 4):
//! the application's own loop (`App::run`), its timers, the close request,
//! the size limits, the scale, input, the clipboard and drops.
//!
//! The test plays everyone else over connections of its own: the window
//! manager (there is none on the server), the person (input injected with
//! XTEST), and the other programs a clipboard or a drag comes from or goes
//! to.
//!
//! The pointer, the keyboard, the clipboard and the resources belong to the
//! whole server, so every test takes one lock, and they are ignored unless
//! asked for. Run them on a server nobody is using:
//!
//! ```sh
//! xvfb-run -a -s "-screen 0 2560x2560x24" \
//!     cargo test -p manguebyte-window --test x11_app -- --ignored
//! ```

#![cfg(target_os = "linux")]

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, mpsc};
use std::time::{Duration, Instant};

use manguebyte_gfx::{IRect, Pixmap, Size};
use manguebyte_window::{
    App, AppWindowOptions, Button, DragData, Event, Handled, Key, MAX_CLIPBOARD_UNITS,
    MAX_ICON_SIDE, PhysicalPoint, PhysicalSize, RunEnd, TimerId, Window, WindowCx, WindowError,
};
use x11rb::connection::Connection as _;
use x11rb::properties::{WmHints, WmSizeHints};
use x11rb::protocol::Event as XEvent;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ConnectionExt as _,
    CreateWindowAux, EventMask, ImageFormat, MapState, PropMode, Property, SELECTION_NOTIFY_EVENT,
    SelectionNotifyEvent, SelectionRequestEvent, WindowClass,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

/// What a test waits for at most.
const PATIENCE: Duration = Duration::from_secs(10);

/// How long a test listens for something that must not happen.
const QUIET: Duration = Duration::from_millis(150);

/// The timer the tests watch the loop with.
const WATCH: TimerId = TimerId(u32::MAX);

const KEY_PRESS: u8 = 2;
const KEY_RELEASE: u8 = 3;
const BUTTON_PRESS: u8 = 4;
const BUTTON_RELEASE: u8 = 5;
const MOTION: u8 = 6;

fn serial() -> MutexGuard<'static, ()> {
    static SERIAL: Mutex<()> = Mutex::new(());
    // A server starts afresh when its last client leaves, and a client that
    // connects meanwhile is dropped: one connection stays for the whole run.
    static KEPT: OnceLock<RustConnection> = OnceLock::new();
    let guard = SERIAL.lock().unwrap_or_else(PoisonError::into_inner);
    KEPT.get_or_init(|| RustConnection::connect(None).expect("an X server").0);
    guard
}

// ---------------------------------------------------------------------------
// The application's loop.

/// Runs the loop of `app` until `done`, which a timer of the application
/// asks every few milliseconds.
#[track_caller]
fn run_until(app: &App, what: &str, mut done: impl FnMut() -> bool + 'static) {
    let reached = Rc::new(Cell::new(false));
    let failure = Rc::new(RefCell::new(None));
    let end = Instant::now() + PATIENCE;
    {
        let (reached, failure) = (Rc::clone(&reached), Rc::clone(&failure));
        app.set_timer(WATCH, 5, move |app: &App| {
            // A panic here would only stop this timer: kept for the test.
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(&mut done)) {
                Ok(false) if Instant::now() < end => return,
                Ok(yes) => reached.set(yes),
                Err(panic) => *failure.borrow_mut() = Some(panic),
            }
            app.quit();
        })
        .expect("a timer");
    }
    let ran = app.run();
    app.kill_timer(WATCH);
    if let Some(panic) = failure.borrow_mut().take() {
        std::panic::resume_unwind(panic);
    }
    let ran = ran.expect("the loop runs");
    // The end of the last window is no success here: the tests that wait
    // for it run the loop themselves and check how it ended.
    assert!(
        reached.get(),
        "no {what} before the loop ended with {ran:?}"
    );
}

/// Runs the loop of `app` for `time`.
fn run_for(app: &App, time: Duration) {
    let end = Instant::now() + time;
    run_until(app, "time", move || Instant::now() >= end);
}

// ---------------------------------------------------------------------------
// A window under test.

type Log = Rc<RefCell<Vec<Event>>>;

#[derive(Default)]
struct Seen {
    events: Log,
    /// What the handler presents when asked to paint.
    picture: RefCell<Option<Pixmap>>,
    /// What each drag event found the drag to carry.
    carried: RefCell<Vec<DragData>>,
    /// Whether drags are refused.
    refuses_drags: Cell<bool>,
    /// Whether a close request is agreed to.
    closes: Cell<bool>,
}

struct Tested {
    window: Window,
    seen: Rc<Seen>,
}

fn open(app: &App, options: AppWindowOptions) -> Tested {
    let seen = Rc::new(Seen::default());
    let handler = {
        let seen = Rc::clone(&seen);
        move |window: &WindowCx<'_>, event: Event| {
            seen.events.borrow_mut().push(event);
            if let Some(data) = window.drag_data() {
                seen.carried.borrow_mut().push((*data).clone());
            }
            match event {
                Event::Paint(damage) => {
                    if let Some(picture) = seen.picture.borrow().as_ref() {
                        window.present(picture, damage.rects()).expect("open");
                    }
                }
                Event::CloseRequested if seen.closes.get() => window.close(),
                Event::DragEnter(_) | Event::DragOver(_) | Event::Drop(_)
                    if seen.refuses_drags.get() =>
                {
                    return Handled::No;
                }
                _ => {}
            }
            Handled::Yes
        }
    };
    let window = app.open_window(options, handler).expect("a window");
    Tested { window, seen }
}

fn options(title: &str, width: f32, height: f32) -> AppWindowOptions {
    AppWindowOptions::new(title, Size::new(width, height))
}

impl Tested {
    fn id(&self) -> u32 {
        u32::try_from(self.window.raw_handle().expect("open")).expect("an X id")
    }

    fn take(&self) -> Vec<Event> {
        self.seen.events.take()
    }

    /// Runs the loop until `count` events that `wanted` picks have come, and
    /// returns them, forgetting every event.
    #[track_caller]
    fn expect(
        &self,
        app: &App,
        what: &str,
        count: usize,
        wanted: impl Fn(&Event) -> bool + 'static,
    ) -> Vec<Event> {
        let wanted = Rc::new(wanted);
        let (events, picks) = (Rc::clone(&self.seen.events), Rc::clone(&wanted));
        run_until(app, what, move || {
            events.borrow().iter().filter(|e| picks(e)).count() >= count
        });
        let found: Vec<Event> = self.take().into_iter().filter(|e| wanted(e)).collect();
        assert!(found.len() >= count, "no {what}: {found:?}");
        found
    }

    /// Runs the loop until the window is on the screen and painted.
    #[track_caller]
    fn painted(&self, app: &App) {
        self.expect(app, "a paint", 1, |e| matches!(e, Event::Paint(_)));
    }
}

/// An opaque picture whose every pixel says where it is.
fn pattern(width: u32, height: u32, tint: u8) -> Pixmap {
    let mut data = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height {
        for x in 0..width {
            data.extend_from_slice(&[
                (x % 251) as u8,
                (y % 241) as u8,
                tint ^ ((x / 251 + y / 241 * 16) as u8),
                255,
            ]);
        }
    }
    Pixmap::from_premultiplied(width, height, data).expect("opaque")
}

/// What `GetImage` should give for `picture`.
fn rgb(picture: &Pixmap) -> Vec<[u8; 3]> {
    picture
        .data()
        .chunks_exact(4)
        .map(|p| [p[0], p[1], p[2]])
        .collect()
}

// ---------------------------------------------------------------------------
// Everyone else, over a connection of their own.

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        CLIPBOARD,
        UTF8_STRING,
        TARGETS,
        TIMESTAMP,
        MULTIPLE,
        ATOM_PAIR,
        TEXT,
        INCR,
        TEXT_PLAIN: b"text/plain",
        TEXT_PLAIN_UTF8: b"text/plain;charset=utf-8",
        URI_LIST: b"text/uri-list",
        IMAGE_PNG: b"image/png",
        WM_PROTOCOLS,
        WM_DELETE_WINDOW,
        _NET_WM_NAME,
        _NET_WM_ICON,
        _NET_WM_USER_TIME,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_NORMAL,
        XdndAware,
        XdndEnter,
        XdndPosition,
        XdndStatus,
        XdndLeave,
        XdndDrop,
        XdndFinished,
        XdndSelection,
        XdndTypeList,
        XdndActionCopy,
        XdndActionLink,
        XdndActionMove,
        TEST_ANSWER: b"MANGUEBYTE_TEST_ANSWER",
        TEST_FIRST: b"MANGUEBYTE_TEST_FIRST",
        TEST_SECOND: b"MANGUEBYTE_TEST_SECOND",
        TEST_THIRD: b"MANGUEBYTE_TEST_THIRD",
    }
}

struct Other {
    conn: RustConnection,
    root: u32,
    atoms: Atoms,
    /// A window of its own, never shown.
    window: u32,
}

impl Other {
    fn new() -> Other {
        let (conn, number) = RustConnection::connect(None).expect("an X server");
        let root = conn.setup().roots[number].root;
        let atoms = Atoms::new(&conn).expect("request").reply().expect("atoms");
        let window = conn.generate_id().expect("an id");
        conn.create_window(
            0,
            window,
            root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        )
        .expect("request")
        .check()
        .expect("a window");
        let other = Other {
            conn,
            root,
            atoms,
            window,
        };
        other.release_everything();
        other.fake(MOTION, 0, 2000, 2000);
        other
    }

    /// Waits until the server has done everything asked so far.
    fn sync(&self) {
        self.conn
            .get_input_focus()
            .expect("request")
            .reply()
            .expect("the server answers");
    }

    fn events(&self) -> Vec<XEvent> {
        self.conn.flush().expect("connected");
        std::iter::from_fn(|| self.conn.poll_for_event().expect("connected")).collect()
    }

    fn fake(&self, kind: u8, detail: u8, x: i16, y: i16) {
        self.conn
            .xtest_fake_input(kind, detail, 0, self.root, x, y, 0)
            .expect("request")
            .check()
            .expect("XTEST");
        self.sync();
    }

    /// The pointer to `(x, y)` of `window`.
    fn pointer(&self, window: u32, x: i16, y: i16) {
        let at = self
            .conn
            .translate_coordinates(window, self.root, x, y)
            .expect("request")
            .reply()
            .expect("a window");
        self.fake(MOTION, 0, at.dst_x, at.dst_y);
    }

    fn click(&self, button: u8) {
        self.fake(BUTTON_PRESS, button, 0, 0);
        self.fake(BUTTON_RELEASE, button, 0, 0);
    }

    fn tap(&self, code: u8) {
        self.fake(KEY_PRESS, code, 0, 0);
        self.fake(KEY_RELEASE, code, 0, 0);
    }

    fn release_everything(&self) {
        let keys = self
            .conn
            .query_keymap()
            .expect("request")
            .reply()
            .expect("keys")
            .keys;
        for code in 8..=255u8 {
            if keys[usize::from(code / 8)] & (1 << (code % 8)) != 0 {
                self.fake(KEY_RELEASE, code, 0, 0);
            }
        }
        for button in 1..=3 {
            self.fake(BUTTON_RELEASE, button, 0, 0);
        }
    }

    fn keycode(&self, keysym: u32) -> u8 {
        let setup = self.conn.setup();
        let (first, last) = (setup.min_keycode, setup.max_keycode);
        let map = self
            .conn
            .get_keyboard_mapping(first, last - first + 1)
            .expect("request")
            .reply()
            .expect("a keyboard map");
        let per = usize::from(map.keysyms_per_keycode);
        let index = map
            .keysyms
            .chunks(per)
            .position(|row| row[0] == keysym)
            .unwrap_or_else(|| panic!("no key types {keysym:#x}"));
        first + index as u8
    }

    fn property(&self, window: u32, property: impl Into<Atom>) -> Option<(Atom, Vec<u8>)> {
        let reply = self
            .conn
            .get_property(false, window, property, AtomEnum::ANY, 0, 1 << 20)
            .expect("request")
            .reply()
            .expect("a window");
        (reply.type_ != x11rb::NONE).then_some((reply.type_, reply.value))
    }

    /// A property of 32-bit values.
    fn values(&self, window: u32, property: impl Into<Atom>) -> Option<Vec<u32>> {
        let (_, bytes) = self.property(window, property)?;
        Some(
            bytes
                .chunks_exact(4)
                .map(|b| u32::from_ne_bytes([b[0], b[1], b[2], b[3]]))
                .collect(),
        )
    }

    fn pixels(&self, window: u32, size: PhysicalSize) -> Vec<[u8; 3]> {
        self.conn
            .get_image(
                ImageFormat::Z_PIXMAP,
                window,
                0,
                0,
                size.width as u16,
                size.height as u16,
                !0,
            )
            .expect("request")
            .reply()
            .expect("the window is on the screen")
            .data
            .chunks_exact(4)
            .map(|p| [p[2], p[1], p[0]])
            .collect()
    }

    fn size_of(&self, window: u32) -> PhysicalSize {
        let g = self
            .conn
            .get_geometry(window)
            .expect("request")
            .reply()
            .expect("a window");
        PhysicalSize::new(u32::from(g.width), u32::from(g.height))
    }

    fn hints(&self, window: u32) -> WmSizeHints {
        WmSizeHints::get_normal_hints(&self.conn, window)
            .expect("request")
            .reply()
            .expect("a window")
            .expect("hints")
    }

    fn map_state(&self, window: u32) -> MapState {
        self.conn
            .get_window_attributes(window)
            .expect("request")
            .reply()
            .expect("a window")
            .map_state
    }

    /// Asks `window` to close, as a window manager does for its close
    /// button.
    fn ask_to_close(&self, window: u32) {
        let message = ClientMessageEvent::new(
            32,
            window,
            self.atoms.WM_PROTOCOLS,
            [self.atoms.WM_DELETE_WINDOW, x11rb::CURRENT_TIME, 0, 0, 0],
        );
        self.conn
            .send_event(false, window, EventMask::NO_EVENT, message)
            .expect("request")
            .check()
            .expect("a window");
        self.sync();
    }

    fn set_resources(&self, resources: Option<&str>) {
        let root = self.conn.setup().roots[0].root;
        match resources {
            Some(text) => {
                self.conn
                    .change_property8(
                        PropMode::REPLACE,
                        root,
                        AtomEnum::RESOURCE_MANAGER,
                        AtomEnum::STRING,
                        text.as_bytes(),
                    )
                    .expect("request");
            }
            None => {
                self.conn
                    .delete_property(root, AtomEnum::RESOURCE_MANAGER.into())
                    .expect("request");
            }
        }
        self.sync();
    }
}

fn is_key(event: &Event) -> bool {
    matches!(event, Event::Key { .. } | Event::Text(_))
}

// ---------------------------------------------------------------------------
// The window and what it tells the window manager.

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn an_application_window_is_a_top_level_window_that_describes_itself() {
    let _serial = serial();
    let other = Other::new();
    let app = App::new().expect("an X server");
    assert!(!app.is_headless());
    let tested = open(
        &app,
        options("Órgão ♪", 320.0, 200.0)
            .with_min_size(Size::new(160.0, 100.0))
            .with_max_size(Size::new(640.0, 400.0))
            .at(PhysicalPoint::new(40, 50))
            .with_file_drops(),
    );
    assert!(tested.window.is_app_window());
    assert!(tested.window.accepts_drops());
    assert_eq!(app.open_windows(), 1);
    tested.painted(&app);
    let id = tested.id();
    let a = other.atoms;

    let tree = other
        .conn
        .query_tree(id)
        .expect("request")
        .reply()
        .expect("a window");
    assert_eq!(tree.parent, other.root, "no host above it");
    assert_eq!(other.map_state(id), MapState::VIEWABLE);
    assert_eq!(other.size_of(id), PhysicalSize::new(320, 200));
    assert_eq!(tested.window.size(), PhysicalSize::new(320, 200));
    let at = other
        .conn
        .translate_coordinates(id, other.root, 0, 0)
        .expect("request")
        .reply()
        .expect("a window");
    assert_eq!((at.dst_x, at.dst_y), (40, 50));

    // Both titles, the old one in UTF-8 as Latin-1 cannot hold it.
    let title = "Órgão ♪".as_bytes().to_vec();
    assert_eq!(
        other.property(id, a._NET_WM_NAME),
        Some((a.UTF8_STRING, title.clone()))
    );
    assert_eq!(
        other.property(id, AtomEnum::WM_NAME),
        Some((a.UTF8_STRING, title))
    );
    let (_, class) = other.property(id, AtomEnum::WM_CLASS).expect("a class");
    let names: Vec<&[u8]> = class.split(|&b| b == 0).collect();
    assert!(
        names[0].starts_with(b"x11_app-") && names[1].starts_with(b"X11_app-"),
        "{names:?}"
    );
    assert_eq!(
        other.values(id, a.WM_PROTOCOLS),
        Some(vec![a.WM_DELETE_WINDOW])
    );
    let hints = WmHints::get(&other.conn, id)
        .expect("request")
        .reply()
        .expect("a window")
        .expect("hints");
    assert_eq!(hints.input, Some(true));
    assert_eq!(
        other.values(id, a._NET_WM_WINDOW_TYPE),
        Some(vec![a._NET_WM_WINDOW_TYPE_NORMAL])
    );
    assert_eq!(other.values(id, a._NET_WM_USER_TIME), None);
    assert_eq!(other.values(id, a.XdndAware), Some(vec![5]));
    let normal = other.hints(id);
    assert_eq!(normal.min_size, Some((160, 100)));
    assert_eq!(normal.max_size, Some((640, 400)));
    assert!(normal.position.is_some());

    // A new title, which Latin-1 holds.
    tested.window.set_title("Caecília\0unseen").expect("open");
    assert_eq!(tested.window.title().as_deref(), Some("Caecília"));
    run_for(&app, QUIET);
    assert_eq!(
        other.property(id, a._NET_WM_NAME),
        Some((a.UTF8_STRING, "Caecília".as_bytes().to_vec()))
    );
    assert_eq!(
        other.property(id, AtomEnum::WM_NAME),
        Some((AtomEnum::STRING.into(), b"Caec\xEDlia".to_vec()))
    );

    // One that takes no drops and is not to take the keyboard says so.
    let quiet = open(&app, options("Quiet", 50.0, 40.0).without_activation());
    quiet.painted(&app);
    assert!(!quiet.window.accepts_drops());
    assert_eq!(other.values(quiet.id(), a.XdndAware), None);
    assert_eq!(other.values(quiet.id(), a._NET_WM_USER_TIME), Some(vec![0]));
    let free = other.hints(quiet.id());
    assert_eq!((free.min_size, free.max_size), (None, None));
    assert_eq!(app.open_windows(), 2);
    drop(quiet);
    assert_eq!(app.open_windows(), 1);
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn an_icon_is_told_to_the_window_manager() {
    let _serial = serial();
    let other = Other::new();
    let app = App::new().expect("an X server");
    let tested = open(&app, options("Icon", 100.0, 80.0));
    tested.painted(&app);
    let (id, property) = (tested.id(), other.atoms._NET_WM_ICON);
    assert_eq!(other.values(id, property), None);
    let small = Pixmap::from_premultiplied(1, 1, vec![64, 32, 0, 128]).expect("premultiplied");
    let large = pattern(64, 64, 9);
    tested
        .window
        .set_icon(&[small, large.clone()])
        .expect("open");
    run_for(&app, QUIET);
    let words = other.values(id, property).expect("an icon");
    assert_eq!(words.len(), 3 + 2 + 64 * 64);
    assert_eq!(words[..5], [1, 1, 0x8080_4000, 64, 64]);
    let [r, g, b] = rgb(&large)[64 * 3 + 5];
    assert_eq!(words[5 + 64 * 3 + 5], u32::from_be_bytes([255, r, g, b]));
    assert_eq!(
        other.property(id, property).map(|(type_, _)| type_),
        Some(AtomEnum::CARDINAL.into())
    );
    // The largest there is goes in one request.
    let largest = Pixmap::new(MAX_ICON_SIDE, MAX_ICON_SIDE).expect("a pixmap");
    tested.window.set_icon(&[largest]).expect("open");
    run_for(&app, QUIET);
    let length = other
        .conn
        .get_property(false, id, property, AtomEnum::CARDINAL, 0, 0)
        .expect("request")
        .reply()
        .expect("a window")
        .bytes_after;
    assert_eq!(length, (2 + MAX_ICON_SIDE * MAX_ICON_SIDE) * 4);
    tested.window.set_icon(&[]).expect("open");
    run_for(&app, QUIET);
    assert_eq!(other.values(id, property), None);
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn pictures_presented_from_the_loop_read_back_from_the_server() {
    let _serial = serial();
    let other = Other::new();
    let app = App::new().expect("an X server");
    let tested = open(&app, options("Picture", 300.0, 200.0));
    let picture = pattern(300, 200, 5);
    *tested.seen.picture.borrow_mut() = Some(picture.clone());
    tested.window.invalidate(IRect::new(0, 0, 300, 200));
    tested.painted(&app);
    run_for(&app, QUIET);
    let shown = other.pixels(tested.id(), PhysicalSize::new(300, 200));
    assert!(shown == rgb(&picture), "the server shows another picture");
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn the_close_button_asks_and_the_application_answers() {
    let _serial = serial();
    let other = Other::new();
    let app = App::new().expect("an X server");
    let tested = open(&app, options("Close", 100.0, 80.0));
    tested.painted(&app);
    let id = tested.id();
    let close = |e: &Event| matches!(e, Event::CloseRequested | Event::Closed);

    // Declined: the window stays.
    other.ask_to_close(id);
    assert_eq!(
        tested.expect(&app, "a close request", 1, close),
        [Event::CloseRequested]
    );
    run_for(&app, QUIET);
    assert!(tested.window.is_open());
    assert_eq!(other.map_state(id), MapState::VIEWABLE);
    assert_eq!(tested.take(), []);

    // Agreed to: the window goes, and the loop with it.
    tested.seen.closes.set(true);
    other.ask_to_close(id);
    assert_eq!(app.run(), Ok(RunEnd::LastWindowClosed));
    assert_eq!(tested.take(), [Event::CloseRequested, Event::Closed]);
    assert!(!tested.window.is_open());
    assert_eq!(tested.window.raw_handle(), None);
    other.sync();
    let gone = other
        .conn
        .get_geometry(id)
        .expect("request")
        .reply()
        .is_err();
    assert!(gone, "the window stayed on the server");
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn the_loop_ends_when_the_last_window_goes_however_it_goes() {
    let _serial = serial();
    let other = Other::new();
    let app = App::new().expect("an X server");
    assert_eq!(app.run(), Ok(RunEnd::LastWindowClosed));

    let first = open(&app, options("First", 100.0, 80.0));
    let hidden = open(&app, options("Hidden", 100.0, 80.0).hidden());
    let killed = open(&app, options("Killed", 100.0, 80.0));
    first.painted(&app);
    assert_eq!(app.open_windows(), 3);
    assert_eq!(other.map_state(hidden.id()), MapState::UNMAPPED);

    // Destroyed by someone else.
    other.conn.destroy_window(first.id()).expect("request");
    other.sync();
    first.expect(&app, "its end", 1, |e| *e == Event::Closed);
    assert_eq!(app.open_windows(), 2);

    // The server drops the window's connection.
    other.conn.kill_client(killed.id()).expect("request");
    other.sync();
    killed.expect(&app, "its end", 1, |e| *e == Event::Closed);
    // The hidden one still counts.
    assert_eq!(app.open_windows(), 1);
    run_for(&app, QUIET);

    // Closed by the program, from a timer of its own.
    let window = hidden.window.cx();
    window.set_timer(TimerId(1), 10).expect("open");
    hidden.expect(&app, "its tick", 1, |e| *e == Event::Timer(TimerId(1)));
    hidden.window.close();
    assert_eq!(app.run(), Ok(RunEnd::LastWindowClosed));
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn input_reaches_the_window_through_the_loop() {
    let _serial = serial();
    let other = Other::new();
    let app = App::new().expect("an X server");
    let tested = open(&app, options("Input", 200.0, 150.0));
    tested.painted(&app);
    let id = tested.id();
    other.pointer(id, 20, 30);
    other.click(1);
    let pointer = tested.expect(&app, "a click", 1, |e| matches!(e, Event::PointerUp { .. }));
    let Event::PointerUp { pointer, button } = pointer[0] else {
        unreachable!("picked above");
    };
    assert_eq!(button, Button::Primary);
    assert_eq!(pointer.physical, PhysicalPoint::new(20, 30));
    // The click took the keyboard, with no window manager to give it.
    let a = other.keycode(u32::from('a'));
    other.tap(a);
    let typed = tested.expect(&app, "a key", 3, is_key);
    assert!(
        matches!(typed[0], Event::Key { key, .. } if key.key == Key::Character('a') && key.pressed),
        "{typed:?}"
    );
    assert_eq!(typed[1], Event::Text('a'));
    other.click(4);
    tested.expect(&app, "a wheel notch", 1, |e| {
        matches!(e, Event::Wheel { .. })
    });
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn quit_ends_the_loop_after_the_event_being_handled() {
    let _serial = serial();
    let other = Other::new();
    let app = App::new().expect("an X server");
    let log: Log = Rc::default();
    let window = {
        let (log, app) = (Rc::clone(&log), app.clone());
        app.clone()
            .open_window(options("Quit", 100.0, 80.0), move |_: &WindowCx<'_>, e| {
                if let Event::PointerDown { .. } = e {
                    log.borrow_mut().push(e);
                    app.quit();
                }
                Handled::Yes
            })
            .expect("a window")
    };
    run_for(&app, QUIET);
    let id = u32::try_from(window.raw_handle().expect("open")).expect("an id");
    other.pointer(id, 5, 5);
    other.click(1);
    other.click(1);
    assert_eq!(app.run(), Ok(RunEnd::Quit));
    assert_eq!(log.borrow().len(), 1, "the second click waits");
    assert!(window.is_open());
    // It comes in the next run.
    assert_eq!(app.run(), Ok(RunEnd::Quit));
    assert_eq!(log.borrow().len(), 2);
    // Asked while the loop is not running, it ends the next run at once.
    app.quit();
    assert_eq!(app.run(), Ok(RunEnd::Quit));
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn the_loop_runs_the_timers_of_the_application_and_of_its_windows() {
    let _serial = serial();
    let _other = Other::new();
    let app = App::new().expect("an X server");
    let tested = open(&app, options("Timers", 100.0, 80.0));
    let hidden = open(&app, options("Hidden", 100.0, 80.0).hidden());
    tested.painted(&app);

    let fast = Rc::new(Cell::new(0u32));
    let counted = Rc::clone(&fast);
    let started = Instant::now();
    app.set_timer(TimerId(1), 20, move |_| counted.set(counted.get() + 1))
        .expect("a period");
    tested.window.set_timer(TimerId(7), 30).expect("open");
    hidden.window.set_timer(TimerId(8), 30).expect("open");
    let (slow, events, others) = (
        Rc::clone(&fast),
        Rc::clone(&tested.seen.events),
        Rc::clone(&hidden.seen.events),
    );
    let ticks = |log: &Log, id: u32| {
        let log = log.borrow();
        log.iter()
            .filter(|e| **e == Event::Timer(TimerId(id)))
            .count()
    };
    run_until(&app, "ticks", move || {
        slow.get() >= 5 && ticks(&events, 7) >= 3 && ticks(&others, 8) >= 3
    });
    // No sooner than asked.
    assert!(started.elapsed() >= Duration::from_millis(100));
    assert!(u128::from(fast.get()) <= started.elapsed().as_millis() / 20);

    // None while the loop does not run, and late ones are not made up.
    let before = fast.get();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(fast.get(), before);
    let counted = Rc::clone(&fast);
    run_until(&app, "a tick", move || counted.get() > before);
    assert!(fast.get() <= before + 2, "{} then {}", before, fast.get());

    // Stopped, they stop.
    assert!(app.kill_timer(TimerId(1)));
    assert!(tested.window.kill_timer(TimerId(7)));
    assert!(hidden.window.kill_timer(TimerId(8)));
    run_for(&app, Duration::from_millis(60));
    tested.take();
    let stopped = fast.get();
    run_for(&app, QUIET);
    assert_eq!(fast.get(), stopped);
    assert_eq!(tested.take(), []);

    // Set again from its own call, with another call.
    let said: Rc<RefCell<Vec<&str>>> = Rc::default();
    let first = Rc::clone(&said);
    app.set_timer(TimerId(2), 10, move |app: &App| {
        first.borrow_mut().push("first");
        let second = Rc::clone(&first);
        app.set_timer(TimerId(2), 10, move |app: &App| {
            second.borrow_mut().push("second");
            app.kill_timer(TimerId(2));
        })
        .expect("a period");
    })
    .expect("a period");
    let heard = Rc::clone(&said);
    run_until(&app, "both calls", move || heard.borrow().len() >= 2);
    run_for(&app, QUIET);
    assert_eq!(*said.borrow(), ["first", "second"]);

    // A call that panics is caught, and its timer stopped.
    let calls = Rc::new(Cell::new(0));
    let counted = Rc::clone(&calls);
    app.set_timer(TimerId(3), 10, move |_| {
        counted.set(counted.get() + 1);
        panic!("a timer's bug, which the test expects");
    })
    .expect("a period");
    run_for(&app, QUIET);
    assert_eq!(calls.get(), 1);
    assert_eq!(app.timers(), []);
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn limits_hold_the_program_and_are_told_to_the_window_manager() {
    let _serial = serial();
    let other = Other::new();
    let app = App::new().expect("an X server");
    let tested = open(
        &app,
        options("Limits", 200.0, 100.0)
            .with_min_size(Size::new(150.0, 80.0))
            .with_max_size(Size::new(300.0, 200.0)),
    );
    tested.painted(&app);
    let id = tested.id();
    let resized = |e: &Event| matches!(e, Event::Resized(_));
    for (asked, given) in [((10, 10), (150, 80)), ((900, 900), (300, 200))] {
        let given = PhysicalSize::new(given.0, given.1);
        tested
            .window
            .resize(PhysicalSize::new(asked.0, asked.1))
            .expect("open");
        assert_eq!(
            tested.expect(&app, "a new size", 1, resized),
            [Event::Resized(given)]
        );
        assert_eq!(tested.window.size(), given);
        assert_eq!(other.size_of(id), given);
    }
    assert_eq!(
        tested.window.size_limits(),
        Some((PhysicalSize::new(150, 80), PhysicalSize::new(300, 200)))
    );

    // A window the person may not resize: its size is both limits, which
    // follow the program's own resizes.
    let fixed = open(&app, options("Fixed", 120.0, 90.0).fixed());
    fixed.painted(&app);
    let hints = other.hints(fixed.id());
    assert_eq!(
        (hints.min_size, hints.max_size),
        (Some((120, 90)), Some((120, 90)))
    );
    fixed
        .window
        .resize(PhysicalSize::new(140, 100))
        .expect("open");
    fixed.expect(&app, "a new size", 1, resized);
    let hints = other.hints(fixed.id());
    assert_eq!(
        (hints.min_size, hints.max_size),
        (Some((140, 100)), Some((140, 100)))
    );
    assert_eq!(other.size_of(fixed.id()), PhysicalSize::new(140, 100));

    // The window manager's resize is heard of.
    let wider = x11rb::protocol::xproto::ConfigureWindowAux::new().width(250);
    other.conn.configure_window(id, &wider).expect("request");
    other.sync();
    assert_eq!(
        tested.expect(&app, "the manager's size", 1, resized),
        [Event::Resized(PhysicalSize::new(250, 200))]
    );
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn a_hidden_window_is_withdrawn_and_comes_back() {
    let _serial = serial();
    let other = Other::new();
    // To see what a window manager would.
    let watch = ChangeWindowAttributesAux::new().event_mask(EventMask::SUBSTRUCTURE_NOTIFY);
    other
        .conn
        .change_window_attributes(other.root, &watch)
        .expect("request");
    let app = App::new().expect("an X server");
    let tested = open(&app, options("Hide", 100.0, 80.0));
    let picture = pattern(100, 80, 3);
    *tested.seen.picture.borrow_mut() = Some(picture.clone());
    tested.window.invalidate(IRect::new(0, 0, 100, 80));
    tested.painted(&app);
    let id = tested.id();
    other.sync();
    other.events();
    tested.window.set_visible(false).expect("open");
    run_for(&app, QUIET);
    assert_eq!(other.map_state(id), MapState::UNMAPPED);
    // The notice ICCCM asks for, sent besides the server's own.
    let notices: Vec<bool> = other
        .events()
        .into_iter()
        .filter_map(|event| match event {
            XEvent::UnmapNotify(unmap) if unmap.window == id => {
                Some(unmap.response_type & 0x80 != 0)
            }
            _ => None,
        })
        .collect();
    assert_eq!(notices, [false, true]);
    tested.window.set_visible(true).expect("open");
    run_for(&app, QUIET);
    assert_eq!(other.map_state(id), MapState::VIEWABLE);
    // Back from the back buffer.
    let shown = other.pixels(id, PhysicalSize::new(100, 80));
    assert!(shown == rgb(&picture), "the server shows another picture");
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn the_window_follows_xft_dpi_keeping_its_logical_size() {
    let _serial = serial();
    let other = Other::new();
    other.set_resources(Some("Xft.dpi:\t192\n"));
    let app = App::new().expect("an X server");
    let tested = open(
        &app,
        options("Scale", 200.0, 100.0).with_min_size(Size::new(100.0, 60.0)),
    );
    tested.painted(&app);
    let id = tested.id();
    assert_eq!(tested.window.scale(), 2.0);
    assert_eq!(other.size_of(id), PhysicalSize::new(400, 200));
    assert_eq!(other.hints(id).min_size, Some((200, 120)));

    other.set_resources(Some("Xft.dpi:\t144\n"));
    let changed = tested.expect(&app, "a new scale and size", 2, |e| {
        matches!(e, Event::ScaleChanged(_) | Event::Resized(_))
    });
    assert_eq!(
        changed,
        [
            Event::ScaleChanged(1.5),
            Event::Resized(PhysicalSize::new(300, 150))
        ]
    );
    assert_eq!(other.size_of(id), PhysicalSize::new(300, 150));
    assert_eq!(other.hints(id).min_size, Some((150, 90)));

    // A scale the program sets holds, and its limits are told.
    tested.window.set_host_scale(Some(1.0)).expect("open");
    tested.expect(&app, "its scale", 1, |e| *e == Event::ScaleChanged(1.0));
    assert_eq!(other.hints(id).min_size, Some((100, 60)));
    other.set_resources(Some("Xft.dpi:\t192\n"));
    run_for(&app, QUIET);
    assert_eq!(other.size_of(id), PhysicalSize::new(300, 150));
    other.set_resources(None);
}

// ---------------------------------------------------------------------------
// The clipboard.

impl Other {
    /// Asks the clipboard's owner for `target`, into `property` of our
    /// window, while the loop of `app` serves it. Returns the property
    /// named in the answer.
    #[track_caller]
    fn ask(self: &Rc<Self>, app: &App, target: Atom, property: Atom) -> Atom {
        self.conn
            .delete_property(self.window, property)
            .expect("request");
        self.conn
            .convert_selection(
                self.window,
                self.atoms.CLIPBOARD,
                target,
                property,
                x11rb::CURRENT_TIME,
            )
            .expect("request");
        let answer = Rc::new(Cell::new(None));
        let (me, got) = (Rc::clone(self), Rc::clone(&answer));
        run_until(app, "an answer", move || {
            for event in me.events() {
                if let XEvent::SelectionNotify(notify) = event {
                    assert_eq!(notify.target, target);
                    got.set(Some(notify.property));
                }
            }
            got.get().is_some()
        });
        answer.get().expect("answered")
    }

    /// The text of the clipboard's owner as `target`, taking it a piece at
    /// a time if the owner says so, while the loop of `app` serves it.
    /// Returns its type, its bytes and how many pieces came.
    #[track_caller]
    fn paste(self: &Rc<Self>, app: &App, target: Atom) -> Option<(Atom, Vec<u8>, usize)> {
        let property = self.atoms.TEST_ANSWER;
        if self.ask(app, target, property) == x11rb::NONE {
            return None;
        }
        let (type_, bytes) = self.property(self.window, property).expect("the answer");
        self.events();
        self.conn
            .delete_property(self.window, property)
            .expect("request");
        if type_ != self.atoms.INCR {
            return Some((type_, bytes, 0));
        }
        type Pieces = (Atom, Vec<u8>, usize);
        let all: Rc<RefCell<(Pieces, bool)>> = Rc::default();
        let (me, got) = (Rc::clone(self), Rc::clone(&all));
        run_until(app, "every piece", move || {
            for event in me.events() {
                let XEvent::PropertyNotify(notify) = event else {
                    continue;
                };
                if notify.atom != property || notify.state != Property::NEW_VALUE {
                    continue;
                }
                let (type_, piece) = me.property(me.window, property).expect("a piece");
                me.conn
                    .delete_property(me.window, property)
                    .expect("request");
                let mut got = got.borrow_mut();
                if piece.is_empty() {
                    got.1 = true;
                } else {
                    got.0.0 = type_;
                    got.0.1.extend_from_slice(&piece);
                    got.0.2 += 1;
                }
            }
            me.conn.flush().expect("connected");
            got.borrow().1
        });
        let (pieces, _) = all.take();
        Some(pieces)
    }
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn the_clipboard_goes_between_the_windows_of_an_application() {
    let _serial = serial();
    let _other = Other::new();
    let app = App::new().expect("an X server");
    let first = open(&app, options("Copy", 100.0, 80.0));
    let second = open(&app, options("Paste", 100.0, 80.0));
    first
        .window
        .write_clipboard_text("-6.0 dB ♪")
        .expect("the selection");
    assert_eq!(
        second.window.read_clipboard_text().as_deref(),
        Some("-6.0 dB ♪")
    );
    second
        .window
        .clipboard()
        .write_text("440 Hz")
        .expect("the selection");
    assert_eq!(
        first.window.clipboard().read_text().as_deref(),
        Some("440 Hz")
    );
    // It outlives the window that wrote it, with the application.
    drop(second);
    assert_eq!(
        first.window.read_clipboard_text().as_deref(),
        Some("440 Hz")
    );
}

/// An application on a thread of its own that copies `text` and serves it
/// until told to stop.
fn copier(text: String) -> (Arc<AtomicBool>, std::thread::JoinHandle<()>) {
    let stop = Arc::new(AtomicBool::new(false));
    let (ready, wait) = mpsc::channel();
    let thread = {
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || {
            let app = App::new().expect("an X server");
            let tested = open(&app, options("Other application", 60.0, 40.0));
            tested
                .window
                .write_clipboard_text(&text)
                .expect("the selection");
            ready.send(()).expect("the test waits");
            run_until(&app, "the test's word", move || stop.load(Ordering::SeqCst));
        })
    };
    wait.recv_timeout(PATIENCE).expect("the other application");
    (stop, thread)
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn the_clipboard_goes_between_two_applications() {
    let _serial = serial();
    let _other = Other::new();
    let app = App::new().expect("an X server");
    let tested = open(&app, options("Paste", 100.0, 80.0));
    // Short text goes whole; 120 000 bytes of it go in two pieces.
    for text in ["Plein jeu ♪".to_owned(), "é".repeat(60_000)] {
        let (stop, thread) = copier(text.clone());
        let pasted = tested.window.read_clipboard_text();
        assert_eq!(pasted.as_ref().map(String::len), Some(text.len()));
        assert!(pasted == Some(text), "other text came");
        // Taken back, the selection is ours again.
        tested
            .window
            .write_clipboard_text("mine")
            .expect("the selection");
        assert_eq!(tested.window.read_clipboard_text().as_deref(), Some("mine"));
        stop.store(true, Ordering::SeqCst);
        thread.join().expect("the other application ran");
    }
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn other_programs_paste_what_the_application_copied() {
    let _serial = serial();
    let other = Rc::new(Other::new());
    let a = other.atoms;
    let app = App::new().expect("an X server");
    let tested = open(&app, options("Copy", 100.0, 80.0));
    let text = "Órgão ♪";
    tested
        .window
        .write_clipboard_text(text)
        .expect("the selection");
    for target in [a.UTF8_STRING, a.TEXT_PLAIN_UTF8, a.TEXT_PLAIN] {
        assert_eq!(
            other.paste(&app, target),
            Some((target, text.as_bytes().to_vec(), 0))
        );
    }
    assert_eq!(
        other.paste(&app, a.TEXT),
        Some((a.UTF8_STRING, text.as_bytes().to_vec(), 0))
    );
    let string = Atom::from(AtomEnum::STRING);
    assert_eq!(
        other.paste(&app, string),
        Some((string, b"\xD3rg\xE3o ?".to_vec(), 0))
    );
    assert_eq!(other.paste(&app, a.IMAGE_PNG), None);

    assert_eq!(other.ask(&app, a.TARGETS, a.TEST_ANSWER), a.TEST_ANSWER);
    let targets = other.values(other.window, a.TEST_ANSWER).expect("targets");
    for target in [
        a.TARGETS,
        a.MULTIPLE,
        a.TIMESTAMP,
        a.UTF8_STRING,
        a.TEXT_PLAIN_UTF8,
        a.TEXT_PLAIN,
        a.TEXT,
        string,
    ] {
        assert!(targets.contains(&target), "{target} of {targets:?}");
    }
    assert_eq!(other.ask(&app, a.TIMESTAMP, a.TEST_ANSWER), a.TEST_ANSWER);
    let taken = other.values(other.window, a.TEST_ANSWER).expect("a time");
    assert!(taken.len() == 1 && taken[0] != 0, "{taken:?}");

    // Several at once, one of which cannot be done.
    let pairs = [
        a.UTF8_STRING,
        a.TEST_FIRST,
        a.IMAGE_PNG,
        a.TEST_SECOND,
        string,
        a.TEST_THIRD,
    ];
    other
        .conn
        .change_property32(
            PropMode::REPLACE,
            other.window,
            a.TEST_ANSWER,
            a.ATOM_PAIR,
            &pairs,
        )
        .expect("request");
    other
        .conn
        .convert_selection(
            other.window,
            a.CLIPBOARD,
            a.MULTIPLE,
            a.TEST_ANSWER,
            x11rb::CURRENT_TIME,
        )
        .expect("request");
    let me = Rc::clone(&other);
    run_until(&app, "all of them", move || {
        me.events()
            .iter()
            .any(|event| matches!(event, XEvent::SelectionNotify(n) if n.property == a.TEST_ANSWER))
    });
    let mut expected = pairs;
    expected[3] = x11rb::NONE;
    assert_eq!(
        other.values(other.window, a.TEST_ANSWER),
        Some(expected.to_vec())
    );
    assert_eq!(
        other.property(other.window, a.TEST_FIRST),
        Some((a.UTF8_STRING, text.as_bytes().to_vec()))
    );
    assert_eq!(other.property(other.window, a.TEST_SECOND), None);
    assert_eq!(
        other.property(other.window, a.TEST_THIRD),
        Some((string, b"\xD3rg\xE3o ?".to_vec()))
    );

    // Large text comes in pieces, whole, however much of it there is.
    let large: String = (0..40_000).map(|n| format!("{n:07} ")).collect();
    tested
        .window
        .write_clipboard_text(&large)
        .expect("the selection");
    let (type_, bytes, pieces) = other.paste(&app, a.UTF8_STRING).expect("text");
    assert_eq!((type_, bytes.len()), (a.UTF8_STRING, large.len()));
    assert!(bytes == large.as_bytes(), "other bytes came");
    assert!(pieces >= 5, "{pieces} pieces");
    // The application itself reads no more of it than any clipboard.
    assert_eq!(
        tested.window.read_clipboard_text().map(|text| text.len()),
        Some(MAX_CLIPBOARD_UNITS)
    );

    // Another program takes the selection: it is read from there.
    other
        .conn
        .set_selection_owner(x11rb::NONE, a.CLIPBOARD, x11rb::CURRENT_TIME)
        .expect("request");
    other.sync();
    run_for(&app, QUIET);
    assert_eq!(tested.window.read_clipboard_text(), None);
    assert_eq!(other.paste(&app, a.UTF8_STRING), None);
}

/// How a program on a thread of its own owns the clipboard.
#[derive(Clone)]
enum Owner {
    /// It gives these bytes as this target, whole.
    Gives(&'static str, Vec<u8>),
    /// It gives these bytes as `UTF8_STRING`, this many at a time.
    Pieces(Vec<u8>, usize),
    /// It refuses every target.
    Refuses,
    /// It never answers.
    Silent,
    /// It starts sending pieces and stops after the first.
    Stalls,
}

/// Takes the clipboard on a thread of its own, as `owner`, until told to
/// stop.
fn other_program(owner: Owner) -> (Arc<AtomicBool>, std::thread::JoinHandle<()>) {
    let stop = Arc::new(AtomicBool::new(false));
    let (ready, wait) = mpsc::channel();
    let thread = {
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || {
            let (conn, number) = RustConnection::connect(None).expect("an X server");
            let root = conn.setup().roots[number].root;
            let a = Atoms::new(&conn).expect("request").reply().expect("atoms");
            let window = conn.generate_id().expect("an id");
            conn.create_window(
                0,
                window,
                root,
                0,
                0,
                1,
                1,
                0,
                WindowClass::INPUT_ONLY,
                x11rb::COPY_FROM_PARENT,
                &CreateWindowAux::new(),
            )
            .expect("request");
            conn.set_selection_owner(window, a.CLIPBOARD, x11rb::CURRENT_TIME)
                .expect("request");
            conn.get_input_focus()
                .expect("request")
                .reply()
                .expect("done");
            ready.send(()).expect("the test waits");
            let mut sending: Option<(u32, Atom, usize)> = None;
            while !stop.load(Ordering::SeqCst) {
                let Some(event) = conn.poll_for_event().expect("connected") else {
                    std::thread::sleep(Duration::from_millis(1));
                    continue;
                };
                match event {
                    XEvent::SelectionRequest(request) => {
                        let property = match &owner {
                            Owner::Silent => continue,
                            Owner::Refuses => x11rb::NONE,
                            Owner::Gives(target, bytes) => {
                                let target = match *target {
                                    "STRING" => AtomEnum::STRING.into(),
                                    _ => a.UTF8_STRING,
                                };
                                if request.target == target {
                                    conn.change_property8(
                                        PropMode::REPLACE,
                                        request.requestor,
                                        request.property,
                                        target,
                                        bytes,
                                    )
                                    .expect("request");
                                    request.property
                                } else {
                                    x11rb::NONE
                                }
                            }
                            Owner::Pieces(..) | Owner::Stalls => {
                                let watch = ChangeWindowAttributesAux::new()
                                    .event_mask(EventMask::PROPERTY_CHANGE);
                                conn.change_window_attributes(request.requestor, &watch)
                                    .expect("request");
                                conn.change_property32(
                                    PropMode::REPLACE,
                                    request.requestor,
                                    request.property,
                                    a.INCR,
                                    &[1],
                                )
                                .expect("request");
                                sending = Some((request.requestor, request.property, 0));
                                request.property
                            }
                        };
                        answer(&conn, &request, property);
                    }
                    XEvent::PropertyNotify(notify) if notify.state == Property::DELETE => {
                        let Some((requestor, property, sent)) = &mut sending else {
                            continue;
                        };
                        if (notify.window, notify.atom) != (*requestor, *property) {
                            continue;
                        }
                        let piece: &[u8] = match &owner {
                            Owner::Pieces(bytes, size) => {
                                &bytes[*sent..bytes.len().min(*sent + size)]
                            }
                            Owner::Stalls if *sent == 0 => b"only this",
                            _ => continue,
                        };
                        conn.change_property8(
                            PropMode::REPLACE,
                            *requestor,
                            *property,
                            a.UTF8_STRING,
                            piece,
                        )
                        .expect("request");
                        *sent += piece.len();
                        if piece.is_empty() {
                            sending = None;
                        }
                        conn.flush().expect("connected");
                    }
                    _ => {}
                }
            }
        })
    };
    wait.recv_timeout(PATIENCE).expect("the other program");
    (stop, thread)
}

fn answer(conn: &RustConnection, request: &SelectionRequestEvent, property: Atom) {
    let notify = SelectionNotifyEvent {
        response_type: SELECTION_NOTIFY_EVENT,
        sequence: 0,
        time: request.time,
        requestor: request.requestor,
        selection: request.selection,
        target: request.target,
        property,
    };
    conn.send_event(false, request.requestor, EventMask::NO_EVENT, notify)
        .expect("request");
    conn.flush().expect("connected");
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn the_application_pastes_what_other_programs_copied() {
    let _serial = serial();
    let _other = Other::new();
    let app = App::new().expect("an X server");
    let tested = open(&app, options("Paste", 100.0, 80.0));
    let pasted = |owner: Owner| {
        let (stop, thread) = other_program(owner);
        let started = Instant::now();
        let text = tested.window.read_clipboard_text();
        let took = started.elapsed();
        stop.store(true, Ordering::SeqCst);
        thread.join().expect("the other program ran");
        (text, took)
    };
    let (text, _) = pasted(Owner::Gives("UTF8_STRING", "Fonds ♪\0no".into()));
    assert_eq!(text.as_deref(), Some("Fonds ♪"));
    // An old program that has only Latin-1.
    let (text, _) = pasted(Owner::Gives("STRING", b"\xD3rg\xE3o".to_vec()));
    assert_eq!(text.as_deref(), Some("Órgão"));
    // A hundred pieces.
    let long = "0123456789".repeat(100);
    let (text, _) = pasted(Owner::Pieces(long.clone().into_bytes(), 10));
    assert_eq!(text, Some(long));
    // Far more than the limit.
    let huge = vec![b'a'; MAX_CLIPBOARD_UNITS * 6];
    let (text, _) = pasted(Owner::Pieces(huge, 50_000));
    assert_eq!(text.map(|text| text.len()), Some(MAX_CLIPBOARD_UNITS));
    let (text, took) = pasted(Owner::Refuses);
    assert_eq!(text, None);
    assert!(took < Duration::from_secs(2), "{took:?}");
    // Owners that never answer, or stop half way, are given up on.
    for owner in [Owner::Silent, Owner::Stalls] {
        let (text, took) = pasted(owner);
        assert_eq!(text, None);
        assert!(
            took >= Duration::from_secs(2) && took < Duration::from_secs(8),
            "{took:?}"
        );
    }
    // Nobody owns it now.
    assert_eq!(tested.window.read_clipboard_text(), None);
}

// ---------------------------------------------------------------------------
// Drops.

/// Data on its way to the window a piece at a time.
struct Sending {
    window: u32,
    property: Atom,
    type_: Atom,
    bytes: Vec<u8>,
    sent: usize,
}

/// A program that drags: the source of XDND, played on a connection of its
/// own while the application's loop runs.
struct Source {
    other: Other,
    /// What it offers, and the bytes of each, `None` for one it refuses.
    offers: Vec<(Atom, Option<Vec<u8>>)>,
    /// The version it says it speaks.
    version: u32,
    /// How many bytes at a time, for data sent in pieces.
    pieces: Cell<Option<usize>>,
    /// Whether it holds back its answers to requests.
    holds: Cell<bool>,
    held: RefCell<Vec<SelectionRequestEvent>>,
    sending: RefCell<Option<Sending>>,
    /// The statuses and finishes the window sent.
    told: RefCell<Vec<[u32; 5]>>,
    finished: RefCell<Vec<[u32; 5]>>,
}

impl Source {
    fn new(offers: Vec<(Atom, Option<Vec<u8>>)>) -> Rc<Source> {
        let other = Other::new();
        let source = Source {
            other,
            offers,
            version: 5,
            pieces: Cell::new(None),
            holds: Cell::new(false),
            held: RefCell::default(),
            sending: RefCell::default(),
            told: RefCell::default(),
            finished: RefCell::default(),
        };
        let o = &source.other;
        o.conn
            .set_selection_owner(o.window, o.atoms.XdndSelection, x11rb::CURRENT_TIME)
            .expect("request");
        o.sync();
        Rc::new(source)
    }

    fn send(&self, target: u32, type_: Atom, data: [u32; 5]) {
        let message = ClientMessageEvent::new(32, target, type_, data);
        self.other
            .conn
            .send_event(false, target, EventMask::NO_EVENT, message)
            .expect("request")
            .check()
            .expect("a window");
    }

    fn enter(&self, target: u32) {
        let types: Vec<Atom> = self.offers.iter().map(|(type_, _)| *type_).collect();
        let more = types.len() > 3;
        if more {
            self.other
                .conn
                .change_property32(
                    PropMode::REPLACE,
                    self.other.window,
                    self.other.atoms.XdndTypeList,
                    AtomEnum::ATOM,
                    &types,
                )
                .expect("request");
        }
        let named = |i: usize| types.get(i).copied().unwrap_or(x11rb::NONE);
        self.send(
            target,
            self.other.atoms.XdndEnter,
            [
                self.other.window,
                (self.version << 24) | u32::from(more),
                named(0),
                named(1),
                named(2),
            ],
        );
    }

    /// The drag is at `(x, y)` of `target`, offering `action`.
    fn position(&self, target: u32, x: i16, y: i16, action: Atom) {
        let at = self
            .other
            .conn
            .translate_coordinates(target, self.other.root, x, y)
            .expect("request")
            .reply()
            .expect("a window");
        let root = (u32::from(at.dst_x as u16) << 16) | u32::from(at.dst_y as u16);
        self.send(
            target,
            self.other.atoms.XdndPosition,
            [self.other.window, 0, root, x11rb::CURRENT_TIME, action],
        );
    }

    fn leave(&self, target: u32) {
        self.send(
            target,
            self.other.atoms.XdndLeave,
            [self.other.window, 0, 0, 0, 0],
        );
    }

    fn drop_on(&self, target: u32) {
        self.send(
            target,
            self.other.atoms.XdndDrop,
            [self.other.window, 0, x11rb::CURRENT_TIME, 0, 0],
        );
    }

    /// Answers what the window asks and notes what it says.
    fn serve(&self) {
        let a = self.other.atoms;
        for event in self.other.events() {
            match event {
                XEvent::SelectionRequest(request) => {
                    if self.holds.get() {
                        self.held.borrow_mut().push(request);
                    } else {
                        self.give(&request);
                    }
                }
                XEvent::ClientMessage(message) if message.type_ == a.XdndStatus => {
                    self.told.borrow_mut().push(message.data.as_data32());
                }
                XEvent::ClientMessage(message) if message.type_ == a.XdndFinished => {
                    self.finished.borrow_mut().push(message.data.as_data32());
                }
                XEvent::PropertyNotify(notify) if notify.state == Property::DELETE => {
                    let mut sending = self.sending.borrow_mut();
                    let Some(data) = sending.as_mut() else {
                        continue;
                    };
                    if (notify.window, notify.atom) != (data.window, data.property) {
                        continue;
                    }
                    let size = self.pieces.get().expect("pieces");
                    let end = data.bytes.len().min(data.sent + size);
                    let piece = data.bytes[data.sent..end].to_vec();
                    self.other
                        .conn
                        .change_property8(
                            PropMode::REPLACE,
                            data.window,
                            data.property,
                            data.type_,
                            &piece,
                        )
                        .expect("request");
                    data.sent = end;
                    if piece.is_empty() {
                        *sending = None;
                    }
                }
                _ => {}
            }
        }
        self.other.conn.flush().expect("connected");
    }

    fn give(&self, request: &SelectionRequestEvent) {
        let a = self.other.atoms;
        assert_eq!(request.selection, a.XdndSelection);
        let bytes = self
            .offers
            .iter()
            .find(|(type_, _)| *type_ == request.target)
            .and_then(|(_, bytes)| bytes.clone());
        let property = match bytes {
            None => x11rb::NONE,
            Some(bytes) => {
                if self.pieces.get().is_some() {
                    let watch =
                        ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE);
                    self.other
                        .conn
                        .change_window_attributes(request.requestor, &watch)
                        .expect("request");
                    self.other
                        .conn
                        .change_property32(
                            PropMode::REPLACE,
                            request.requestor,
                            request.property,
                            a.INCR,
                            &[1],
                        )
                        .expect("request");
                    *self.sending.borrow_mut() = Some(Sending {
                        window: request.requestor,
                        property: request.property,
                        type_: request.target,
                        bytes,
                        sent: 0,
                    });
                } else {
                    self.other
                        .conn
                        .change_property8(
                            PropMode::REPLACE,
                            request.requestor,
                            request.property,
                            request.target,
                            &bytes,
                        )
                        .expect("request");
                }
                request.property
            }
        };
        answer(&self.other.conn, request, property);
    }

    /// Runs the loop of `app`, serving, until `done`.
    #[track_caller]
    fn run_until(self: &Rc<Self>, app: &App, what: &str, done: impl Fn(&Source) -> bool + 'static) {
        let me = Rc::clone(self);
        run_until(app, what, move || {
            me.serve();
            done(&me)
        });
    }

    /// The next status the window sends.
    #[track_caller]
    fn status(self: &Rc<Self>, app: &App) -> [u32; 5] {
        self.run_until(app, "a status", |source| !source.told.borrow().is_empty());
        self.told.borrow_mut().remove(0)
    }

    #[track_caller]
    fn finish(self: &Rc<Self>, app: &App) -> [u32; 5] {
        self.run_until(app, "the finish", |source| {
            !source.finished.borrow().is_empty()
        });
        self.finished.borrow_mut().remove(0)
    }
}

fn is_drag(event: &Event) -> bool {
    matches!(
        event,
        Event::DragEnter(_) | Event::DragOver(_) | Event::DragLeave | Event::Drop(_)
    )
}

#[derive(Debug, PartialEq)]
enum Heard {
    Enter(i32, i32),
    Over(i32, i32),
    Leave,
    Drop(i32, i32),
}

fn heard(events: Vec<Event>) -> Vec<Heard> {
    events
        .into_iter()
        .filter(is_drag)
        .map(|event| match event {
            Event::DragEnter(p) => Heard::Enter(p.physical.x, p.physical.y),
            Event::DragOver(p) => Heard::Over(p.physical.x, p.physical.y),
            Event::Drop(p) => Heard::Drop(p.physical.x, p.physical.y),
            _ => Heard::Leave,
        })
        .collect()
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn files_and_text_dropped_by_another_program_arrive() {
    let _serial = serial();
    let app = App::new().expect("an X server");
    let tested = open(&app, options("Drops", 200.0, 100.0).with_file_drops());
    tested.painted(&app);
    let id = tested.id();
    let atoms = Other::new().atoms;
    let list = b"file:///tmp/kick%20drum.wav\r\nfile:///tmp/snare.wav\r\n".to_vec();
    let source = Source::new(vec![
        (atoms.URI_LIST, Some(list)),
        (atoms.UTF8_STRING, Some("two drums ♪".into())),
    ]);
    let a = source.other.atoms;
    let carried =
        DragData::files(["/tmp/kick drum.wav", "/tmp/snare.wav"]).with_text("two drums ♪");

    source.enter(id);
    source.position(id, 10, 20, a.XdndActionCopy);
    // Taken, wherever it goes, as a copy.
    assert_eq!(source.status(&app), [id, 3, 0, 0, a.XdndActionCopy]);
    assert_eq!(heard(tested.take()), [Heard::Enter(10, 20)]);
    assert_eq!(tested.seen.carried.take(), std::slice::from_ref(&carried));
    // A move is answered with a copy, never a move.
    source.position(id, 30, 40, a.XdndActionMove);
    assert_eq!(source.status(&app), [id, 3, 0, 0, a.XdndActionCopy]);
    assert_eq!(heard(tested.take()), [Heard::Over(30, 40)]);
    // A link is a link.
    source.position(id, 31, 41, a.XdndActionLink);
    assert_eq!(source.status(&app), [id, 3, 0, 0, a.XdndActionLink]);
    source.position(id, 32, 42, a.XdndActionCopy);
    source.status(&app);
    tested.take();
    tested.seen.carried.take();
    source.drop_on(id);
    assert_eq!(source.finish(&app), [id, 1, a.XdndActionCopy, 0, 0]);
    assert_eq!(heard(tested.take()), [Heard::Drop(32, 42)]);
    assert_eq!(tested.seen.carried.take(), [carried]);
    assert_eq!(tested.window.drag_data(), None);

    // A drag that leaves.
    source.enter(id);
    source.position(id, 5, 6, a.XdndActionCopy);
    source.status(&app);
    source.leave(id);
    tested.expect(&app, "the leave", 1, |e| *e == Event::DragLeave);
    // A position after it says nothing.
    source.position(id, 7, 8, a.XdndActionCopy);
    run_for(&app, QUIET);
    source.serve();
    assert_eq!(source.told.take(), [] as [[u32; 5]; 0]);
    assert_eq!(heard(tested.take()), []);
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn a_refused_drag_is_refused_and_never_dropped() {
    let _serial = serial();
    let app = App::new().expect("an X server");
    let tested = open(&app, options("Refuses", 200.0, 100.0).with_file_drops());
    tested.painted(&app);
    tested.seen.refuses_drags.set(true);
    let id = tested.id();
    let atoms = Other::new().atoms;
    let source = Source::new(vec![(atoms.UTF8_STRING, Some(b"no".to_vec()))]);
    let a = source.other.atoms;
    source.enter(id);
    source.position(id, 10, 20, a.XdndActionCopy);
    assert_eq!(source.status(&app), [id, 2, 0, 0, x11rb::NONE]);
    // A source that drops all the same is told it was not taken, and the
    // window hears the drag leave.
    source.drop_on(id);
    assert_eq!(source.finish(&app), [id, 0, x11rb::NONE, 0, 0]);
    assert_eq!(heard(tested.take()), [Heard::Enter(10, 20), Heard::Leave]);
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn drags_of_every_shape_are_read() {
    let _serial = serial();
    let app = App::new().expect("an X server");
    let tested = open(&app, options("Shapes", 200.0, 100.0).with_file_drops());
    tested.painted(&app);
    let id = tested.id();
    let atoms = Other::new().atoms;
    let drag = |source: &Rc<Source>| {
        let a = source.other.atoms;
        source.enter(id);
        source.position(id, 1, 2, a.XdndActionCopy);
        let status = source.status(&app);
        source.drop_on(id);
        let finished = source.finish(&app);
        let data = tested.seen.carried.take().pop();
        tested.take();
        (status[1] & 1, finished[1], data)
    };

    // More than three types, listed on the source's window, and a list of
    // files that comes in pieces.
    let list: String = (0..500).map(|n| format!("file:///s/{n}.wav\r\n")).collect();
    let source = Source::new(vec![
        (atoms.IMAGE_PNG, None),
        (atoms.TEXT_PLAIN, Some(b"unread".to_vec())),
        (atoms.URI_LIST, Some(list.into_bytes())),
        (atoms.UTF8_STRING, Some(b"read".to_vec())),
    ]);
    source.pieces.set(Some(1000));
    let (taken, finished, data) = drag(&source);
    assert_eq!((taken, finished), (1, 1));
    let data = data.expect("data");
    assert_eq!(data.files.len(), 500);
    assert_eq!(data.files[499], PathBuf::from("/s/499.wav"));
    assert_eq!(data.text.as_deref(), Some("read"));

    // Old programs: version 3, Latin-1.
    let mut old = Source::new(vec![(
        AtomEnum::STRING.into(),
        Some(b"\xD3rg\xE3o".to_vec()),
    )]);
    Rc::get_mut(&mut old).expect("alone").version = 3;
    let (taken, finished, data) = drag(&old);
    assert_eq!((taken, finished), (1, 1));
    assert_eq!(data, Some(DragData::text("Órgão")));

    // A list the source cannot give: the text alone.
    let partial = Source::new(vec![
        (atoms.URI_LIST, None),
        (atoms.TEXT_PLAIN_UTF8, Some(b"words".to_vec())),
    ]);
    assert_eq!(drag(&partial), (1, 1, Some(DragData::text("words"))));

    // Nothing a window takes.
    let picture = Source::new(vec![(atoms.IMAGE_PNG, Some(vec![0]))]);
    assert_eq!(drag(&picture), (0, 0, None));
    assert!(tested.window.is_open());
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn a_drop_waits_for_slow_data_and_a_lost_source_leaves() {
    let _serial = serial();
    let app = App::new().expect("an X server");
    let tested = open(&app, options("Slow", 200.0, 100.0).with_file_drops());
    tested.painted(&app);
    let id = tested.id();
    let atoms = Other::new().atoms;
    let source = Source::new(vec![(atoms.UTF8_STRING, Some(b"late".to_vec()))]);
    let a = source.other.atoms;
    source.holds.set(true);
    source.enter(id);
    source.position(id, 10, 20, a.XdndActionCopy);
    source.drop_on(id);
    source.run_until(&app, "the request", |s| !s.held.borrow().is_empty());
    run_for(&app, QUIET);
    // Nothing is said before the data comes.
    assert_eq!(heard(tested.take()), []);
    assert_eq!(source.told.borrow().len(), 0);
    let request = source.held.borrow_mut().remove(0);
    source.holds.set(false);
    source.give(&request);
    assert_eq!(source.finish(&app), [id, 1, a.XdndActionCopy, 0, 0]);
    assert_eq!(
        heard(tested.take()),
        [Heard::Enter(10, 20), Heard::Drop(10, 20)]
    );
    // The drop was the source's last word: no status comes after it.
    assert_eq!(source.told.borrow().len(), 0, "a status after the drop");

    // The source goes in the middle of a drag.
    source.enter(id);
    source.position(id, 3, 4, a.XdndActionCopy);
    source.status(&app);
    source
        .other
        .conn
        .destroy_window(source.other.window)
        .expect("request");
    source.other.sync();
    tested.expect(&app, "the leave", 1, |e| *e == Event::DragLeave);

    // A window that takes no drops ignores a source that sends one anyway.
    let deaf = open(&app, options("Deaf", 100.0, 80.0));
    deaf.painted(&app);
    let source = Source::new(vec![(atoms.UTF8_STRING, Some(b"no".to_vec()))]);
    source.enter(deaf.id());
    source.position(deaf.id(), 1, 1, a.XdndActionCopy);
    source.drop_on(deaf.id());
    run_for(&app, QUIET);
    source.serve();
    assert_eq!(heard(deaf.take()), []);
    assert_eq!(source.told.take(), [] as [[u32; 5]; 0]);
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn a_dropped_drag_that_is_given_up_is_finished_as_refused() {
    let _serial = serial();
    let app = App::new().expect("an X server");
    let tested = open(&app, options("Given up", 200.0, 100.0).with_file_drops());
    tested.painted(&app);
    let id = tested.id();
    let source = Source::new(vec![(
        Other::new().atoms.UTF8_STRING,
        Some(b"late".to_vec()),
    )]);
    let a = source.other.atoms;
    source.holds.set(true);
    source.enter(id);
    source.position(id, 10, 20, a.XdndActionCopy);
    source.drop_on(id);
    source.run_until(&app, "the request", |s| !s.held.borrow().is_empty());
    // A new drag begins before the data of the dropped one has come: the
    // source is owed an answer, and it is a refusal.
    source.enter(id);
    assert_eq!(source.finish(&app), [id, 0, 0, 0, 0]);
    assert_eq!(heard(tested.take()), []);
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn an_application_window_has_no_file_dialogs_yet() {
    let _serial = serial();
    let _other = Other::new();
    let app = App::new().expect("an X server");
    let tested = open(&app, options("Alone", 100.0, 80.0));
    assert_eq!(
        tested
            .window
            .open_files(&manguebyte_window::FileDialog::new()),
        Err(WindowError::Unavailable("file dialogs"))
    );
}
