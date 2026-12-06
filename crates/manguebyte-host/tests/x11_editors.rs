//! The editors of Mangue Pluck and Mangue Duck, hosted through CLAP and
//! through VST 3 on a virtual X server (ADR 0028, part 3).
//!
//! This test is an application, and `manguebyte-host` is its plugin host:
//! it loads the shared libraries cargo builds for the two example plugins,
//! makes the window each editor goes in on the X server, and then plays the
//! application's loop, which is what a Linux editor has no loop of its own
//! without. It watches the descriptors the editor asked to be told about
//! (CLAP's `posix-fd-support`, VST 3's `IRunLoop`) with `poll`, tells the
//! plugin when one is ready, and calls `pump` when the editor's timers are
//! due. Everything the plugin does goes through the real C and COM
//! interfaces of the format.
//!
//! What it proves, for each format and each plugin:
//!
//! - the editor opens inside the application's window, at its size, and
//!   draws: the pixels the server shows are the ones the same editor draws
//!   in a window of no system (Mangue Duck, exactly), and its background is
//!   the theme's;
//! - a drag injected with the XTEST extension is a gesture that reaches the
//!   host through `pump`, and reaches the plugin's processor: Mangue Pluck
//!   reports it in a block of its audio half, Mangue Duck ducks by the new
//!   depth from the first frame of the next block (VST 3) or answers a
//!   flush (CLAP);
//! - the editor is resized to a new scale, closes and opens again twenty
//!   times, and leaves nothing behind: no window, no descriptor, no timer;
//! - the editor of a plugin that is dropped with it open goes with it, and a
//!   parent window destroyed under an open editor is survived;
//! - two plugin binaries, with their editors open at once in one process,
//!   draw their own pictures and keep their own edits.
//!
//! The editors refuse a host that gives them no timers or descriptors; that
//! is checked in `manguebyte-gui`, where a host can be made to offer
//! nothing.
//!
//! The tests share the server's pointer and keyboard, so they run one at a
//! time, and are ignored unless asked for, since they need a server nobody
//! is using:
//!
//! ```sh
//! xvfb-run -a -s "-screen 0 2560x2560x24" \
//!     cargo test -p manguebyte-host --test x11_editors -- --ignored
//! ```
#![cfg(all(target_os = "linux", feature = "clap", feature = "vst3", not(miri)))]
// Every `unsafe` block here borrows a descriptor a plugin asked to be
// watched, for one call to `poll`.
#![allow(clippy::undocumented_unsafe_blocks)]

mod common;

use std::os::fd::BorrowedFd;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use manguebyte_core::{AudioBuffer, ParamId};
use manguebyte_dsp::event::EventBuffer;
use manguebyte_dsp::{ProcessContext, Processor, Transport};
use manguebyte_gui::HeadlessEditor;
use manguebyte_host::clap::{ClapLibrary, ClapPlugin, HostEvent as ClapEvent, OutputKind};
use manguebyte_host::editor::{EditorRequest, EditorSize, FdInterest, FdWatch, ParentWindow};
use manguebyte_host::vst3::{HostEvent as Vst3Event, Vst3Module, Vst3Plugin};
use manguebyte_plugin::Plugin;
use manguebyte_plugin::editor::testing::RecordingEditorHost;
use manguebyte_plugin::editor::{EditorContext, EditorSpec};
use manguebyte_ui::Role;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{
    ConnectionExt as _, CreateWindowAux, EventMask, ImageFormat, ImageOrder, WindowClass,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

/// The two plugins: the crate that builds each, its id, and its editor's
/// size at scale 1, written out. Only Mangue Duck's crate is linked into
/// this executable (for the picture its editor draws with no window): two
/// plugin crates in one executable would clash on their exported entry
/// points, so Mangue Pluck's constants are not named.
const PLUGINS: [(&str, &str, (u32, u32)); 2] = [
    ("mangue_pluck", "org.manguebyte.pluck", (520, 260)),
    ("mangue_duck", "org.manguebyte.duck", (440, 210)),
];

/// The background of the editors' theme, as the server shows it.
const BACKGROUND: [u8; 3] = [0x10, 0x11, 0x16];

/// What a test waits for at most.
const PATIENCE: Duration = Duration::from_secs(10);

/// Where the application's windows are on the screen.
const PARENT_AT: (i16, i16) = (20, 30);

const BUTTON_PRESS: u8 = 4;
const BUTTON_RELEASE: u8 = 5;
const MOTION: u8 = 6;

/// Keeps the tests apart: they share the server's pointer, and a server
/// starts afresh when its last client leaves, so one connection is kept for
/// the whole run.
fn serial() -> MutexGuard<'static, ()> {
    static SERIAL: Mutex<()> = Mutex::new(());
    static KEPT: OnceLock<RustConnection> = OnceLock::new();
    let guard = SERIAL.lock().unwrap_or_else(PoisonError::into_inner);
    KEPT.get_or_init(|| RustConnection::connect(None).expect("an X server").0);
    guard
}

// --- The application's side of the server -----------------------------------

/// The application: its connection, and the windows it makes.
struct Screen {
    conn: RustConnection,
    root: u32,
}

/// A window of the application's, for an editor to go in.
struct Parent {
    id: u32,
}

impl Screen {
    fn new() -> Screen {
        let (conn, number) = RustConnection::connect(None).expect("an X server");
        let root = conn.setup().roots[number].root;
        let screen = Screen { conn, root };
        // Every button up, and the pointer in a corner outside the windows.
        for button in 1..=3 {
            screen.fake(BUTTON_RELEASE, button, 0, 0);
        }
        screen.fake(MOTION, 0, 1, 1);
        screen
    }

    /// Waits until the server has done everything asked so far.
    fn sync(&self) {
        self.conn
            .get_input_focus()
            .expect("request")
            .reply()
            .expect("the server answers");
    }

    /// A window of `width` by `height` at [`PARENT_AT`], shown, as an
    /// application makes for an editor.
    fn parent(&self, width: u32, height: u32) -> Parent {
        self.parent_at(PARENT_AT, width, height)
    }

    /// A window of `width` by `height` at `at`, shown. Windows that overlap
    /// cannot be read back where they are covered.
    fn parent_at(&self, at: (i16, i16), width: u32, height: u32) -> Parent {
        let id = self.conn.generate_id().expect("an id");
        self.conn
            .create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                id,
                self.root,
                at.0,
                at.1,
                width as u16,
                height as u16,
                0,
                WindowClass::INPUT_OUTPUT,
                x11rb::COPY_FROM_PARENT,
                &CreateWindowAux::new()
                    .override_redirect(1)
                    .event_mask(EventMask::STRUCTURE_NOTIFY),
            )
            .expect("request")
            .check()
            .expect("a parent window");
        self.conn.map_window(id).expect("request");
        self.sync();
        Parent { id }
    }

    fn destroy(&self, parent: &Parent) {
        self.conn.destroy_window(parent.id).expect("request");
        self.sync();
    }

    /// The windows inside `parent`.
    fn children(&self, parent: &Parent) -> Vec<u32> {
        self.sync();
        self.conn
            .query_tree(parent.id)
            .expect("request")
            .reply()
            .expect("the parent exists")
            .children
    }

    /// The size of `window`.
    fn size(&self, window: u32) -> (u32, u32) {
        let geometry = self
            .conn
            .get_geometry(window)
            .expect("request")
            .reply()
            .expect("a window");
        (u32::from(geometry.width), u32::from(geometry.height))
    }

    /// The red, green and blue of every pixel of the `size` of `window`
    /// that is there, as the server shows them.
    fn pixels(&self, window: u32, (width, height): (u32, u32)) -> Vec<[u8; 3]> {
        let image = self
            .conn
            .get_image(
                ImageFormat::Z_PIXMAP,
                window,
                0,
                0,
                width as u16,
                height as u16,
                !0,
            )
            .expect("request")
            .reply()
            .expect("the window is on the screen");
        assert_eq!(image.depth, 24);
        assert_eq!(self.conn.setup().image_byte_order, ImageOrder::LSB_FIRST);
        image
            .data
            .chunks_exact(4)
            .map(|p| [p[2], p[1], p[0]])
            .collect()
    }

    /// Sends a button or the pointer's motion through XTEST.
    fn fake(&self, kind: u8, detail: u8, x: i16, y: i16) {
        self.conn
            .xtest_fake_input(kind, detail, 0, self.root, x, y, 0)
            .expect("request")
            .check()
            .expect("XTEST");
        self.sync();
    }

    /// The pointer to `(x, y)` of the application's windows.
    fn pointer(&self, x: i32, y: i32) {
        self.fake(
            MOTION,
            0,
            PARENT_AT.0 + i16::try_from(x).expect("on the screen"),
            PARENT_AT.1 + i16::try_from(y).expect("on the screen"),
        );
    }
}

// --- A plugin in either format ----------------------------------------------

/// What a hosted editor tells the application, in either format.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Seen {
    Begin(ParamId),
    Value(ParamId, f64),
    End(ParamId),
    Resize(EditorSize),
    Closed,
}

/// A hosted plugin, CLAP or VST 3, with the calls an application makes for
/// its editor.
enum Plug {
    Clap(Box<ClapPlugin>),
    Vst3(Box<Vst3Plugin>),
}

impl Plug {
    fn open(&mut self, parent: &Parent, scale: f64) -> Result<EditorSize, String> {
        let parent = ParentWindow::x11(u64::from(parent.id)).expect("not zero");
        match self {
            Plug::Clap(plugin) => plugin
                .open_editor(parent, Some(scale))
                .map_err(|e| e.to_string()),
            Plug::Vst3(plugin) => plugin
                .open_editor(parent, Some(scale))
                .map_err(|e| e.to_string()),
        }
    }

    fn close(&mut self) {
        match self {
            Plug::Clap(plugin) => plugin.close_editor(),
            Plug::Vst3(plugin) => plugin.close_editor(),
        }
    }

    fn is_open(&self) -> bool {
        match self {
            Plug::Clap(plugin) => plugin.is_editor_open(),
            Plug::Vst3(plugin) => plugin.is_editor_open(),
        }
    }

    fn size(&self) -> Option<EditorSize> {
        match self {
            Plug::Clap(plugin) => plugin.editor_size(),
            Plug::Vst3(plugin) => plugin.editor_size(),
        }
    }

    fn set_size(&mut self, size: EditorSize) -> Option<EditorSize> {
        match self {
            Plug::Clap(plugin) => plugin.set_editor_size(size).ok(),
            Plug::Vst3(plugin) => plugin.set_editor_size(size).ok(),
        }
    }

    fn set_scale(&mut self, scale: f64) {
        match self {
            Plug::Clap(plugin) => plugin.set_editor_scale(scale).expect("the editor takes it"),
            Plug::Vst3(plugin) => plugin.set_editor_scale(scale).expect("the editor takes it"),
        }
    }

    fn fds(&self) -> Vec<FdWatch> {
        match self {
            Plug::Clap(plugin) => plugin.editor_fds(),
            Plug::Vst3(plugin) => plugin.editor_fds(),
        }
    }

    fn fd_ready(&mut self, fd: i32) {
        let ready = FdInterest {
            read: true,
            ..FdInterest::default()
        };
        match self {
            Plug::Clap(plugin) => plugin.editor_fd_ready(fd, ready),
            Plug::Vst3(plugin) => plugin.editor_fd_ready(fd, ready),
        }
    }

    fn next_timer(&self) -> Option<Instant> {
        match self {
            Plug::Clap(plugin) => plugin.next_editor_timer(),
            Plug::Vst3(plugin) => plugin.next_editor_timer(),
        }
    }

    /// The editor's part of what `pump` reports.
    fn pump(&mut self) -> Vec<Seen> {
        match self {
            Plug::Clap(plugin) => plugin
                .pump()
                .into_iter()
                .filter_map(|event| match event {
                    ClapEvent::GestureBegin { param } => Some(Seen::Begin(param)),
                    ClapEvent::ParamValue { param, value } => Some(Seen::Value(param, value)),
                    ClapEvent::GestureEnd { param } => Some(Seen::End(param)),
                    ClapEvent::Editor(EditorRequest::Resize(size)) => Some(Seen::Resize(size)),
                    ClapEvent::Editor(EditorRequest::Closed) => Some(Seen::Closed),
                    _ => None,
                })
                .collect(),
            Plug::Vst3(plugin) => plugin
                .pump()
                .into_iter()
                .filter_map(|event| match event {
                    Vst3Event::GestureBegin { param } => Some(Seen::Begin(param)),
                    Vst3Event::ParamValue { param, value } => Some(Seen::Value(param, value)),
                    Vst3Event::GestureEnd { param } => Some(Seen::End(param)),
                    Vst3Event::Editor(EditorRequest::Resize(size)) => Some(Seen::Resize(size)),
                    Vst3Event::Editor(EditorRequest::Closed) => Some(Seen::Closed),
                    _ => None,
                })
                .collect(),
        }
    }

    /// The host's view of a parameter's value, in the format's own scale.
    fn value(&self, param: ParamId) -> Option<f64> {
        match self {
            Plug::Clap(plugin) => plugin.param_value(param),
            Plug::Vst3(plugin) => plugin.param_value(param),
        }
    }

    /// The id the format gives the parameter called `name`: VST 3 keeps
    /// the top half of the range for hosts.
    fn param(&self, name: &str) -> ParamId {
        let id = ParamId::from_name(name);
        match self {
            Plug::Clap(_) => id,
            Plug::Vst3(_) => common::vst3_id(id),
        }
    }

    fn format(&self) -> &'static str {
        match self {
            Plug::Clap(_) => "CLAP",
            Plug::Vst3(_) => "VST 3",
        }
    }
}

/// The shared libraries of one example plugin, loaded once for both
/// formats.
struct Binary {
    crate_name: &'static str,
    id: &'static str,
    size: EditorSize,
    clap: ClapLibrary,
    vst3: Vst3Module,
}

impl Binary {
    fn load(index: usize) -> Binary {
        let (crate_name, id, (width, height)) = PLUGINS[index];
        let path = common::built_library(crate_name);
        Binary {
            crate_name,
            id,
            size: EditorSize::new(width, height),
            clap: common::load(&path).expect("the plugin loads"),
            vst3: common::load_vst3(&path).expect("the plugin loads"),
        }
    }

    fn clap(&self) -> Plug {
        Plug::Clap(Box::new(
            self.clap.create(self.id).expect("the plugin is created"),
        ))
    }

    fn vst3(&self) -> Plug {
        let class = self.vst3.classes()[0].id;
        Plug::Vst3(Box::new(
            self.vst3.create(class).expect("the plugin is created"),
        ))
    }

    /// A plugin of each format.
    fn both(&self) -> [Plug; 2] {
        [self.clap(), self.vst3()]
    }
}

// --- The application's loop --------------------------------------------------

/// One turn of an application's loop over `plugs`: waits for what they
/// asked to be told about or for their next timer, whichever comes first
/// but within `wait`, tells each plugin which descriptors are ready, and
/// calls `pump`, which fires the timers due. What each reported goes to
/// `seen`.
fn turn(plugs: &mut [&mut Plug], seen: &mut [Vec<Seen>], wait: Duration) {
    let now = Instant::now();
    let wait = plugs
        .iter()
        .filter_map(|plug| plug.next_timer())
        .map(|due| due.saturating_duration_since(now))
        .fold(wait, Duration::min);
    let watched: Vec<(usize, i32)> = plugs
        .iter()
        .enumerate()
        .flat_map(|(index, plug)| plug.fds().into_iter().map(move |watch| (index, watch.fd)))
        .collect();
    let ready: Vec<(usize, i32)> = {
        let borrowed: Vec<BorrowedFd<'_>> = watched
            .iter()
            // SAFETY: a watched descriptor is open: the plugin unregisters it
            // before it closes it, and nothing runs between taking the list
            // and the end of the poll.
            .map(|&(_, fd)| unsafe { BorrowedFd::borrow_raw(fd) })
            .collect();
        let mut fds: Vec<PollFd<'_>> = borrowed
            .iter()
            .map(|fd| PollFd::new(fd, PollFlags::IN))
            .collect();
        let timeout = Timespec {
            tv_sec: wait.as_secs() as _,
            tv_nsec: wait.subsec_nanos() as _,
        };
        if fds.is_empty() {
            std::thread::sleep(wait);
        } else {
            poll(&mut fds, Some(&timeout)).expect("poll");
        }
        fds.iter()
            .zip(&watched)
            .filter(|(fd, _)| !fd.revents().is_empty())
            .map(|(_, &which)| which)
            .collect()
    };
    for (index, fd) in ready {
        plugs[index].fd_ready(fd);
    }
    for (index, plug) in plugs.iter_mut().enumerate() {
        seen[index].extend(plug.pump());
    }
}

/// Runs the loop over `plugs` for `duration`, and returns what each
/// reported.
fn run_all(plugs: &mut [&mut Plug], duration: Duration) -> Vec<Vec<Seen>> {
    let mut seen = vec![Vec::new(); plugs.len()];
    let end = Instant::now() + duration;
    while Instant::now() < end {
        turn(plugs, &mut seen, end - Instant::now());
    }
    seen
}

/// Runs the loop over one plugin for `duration`.
fn run(plug: &mut Plug, duration: Duration) -> Vec<Seen> {
    run_all(&mut [plug], duration).remove(0)
}

/// Runs the loop over `plugs` until `done` is true of what they reported or
/// of the pictures, or [`PATIENCE`] passes. Returns what each reported.
fn run_until(
    plugs: &mut [&mut Plug],
    mut done: impl FnMut(&[Vec<Seen>]) -> bool,
) -> Vec<Vec<Seen>> {
    let mut seen = vec![Vec::new(); plugs.len()];
    let end = Instant::now() + PATIENCE;
    while Instant::now() < end && !done(&seen) {
        turn(plugs, &mut seen, Duration::from_millis(20));
    }
    seen
}

// --- Pictures -----------------------------------------------------------------

/// Runs `plug` until the editor in `child` has drawn: its corner is the
/// theme's background, more than one colour is on show, and the picture is
/// the same 120 ms later. Returns what the server shows.
fn drawn(screen: &Screen, plug: &mut Plug, child: u32, size: EditorSize) -> Vec<[u8; 3]> {
    let size = (size.width, size.height);
    let mut picture = Vec::new();
    run_until(&mut [&mut *plug], |_| {
        picture = screen.pixels(child, size);
        picture.first() == Some(&BACKGROUND) && picture.iter().any(|&pixel| pixel != BACKGROUND)
    });
    run(plug, Duration::from_millis(120));
    let settled = screen.pixels(child, size);
    if settled != picture {
        // Still drawing: once more, after the editor has had its time.
        run(plug, Duration::from_millis(400));
        picture = screen.pixels(child, size);
    } else {
        picture = settled;
    }
    assert_eq!(picture.first(), Some(&BACKGROUND), "the editor drew");
    assert!(
        picture.iter().any(|&pixel| pixel != BACKGROUND),
        "the editor drew more than its background"
    );
    picture
}

/// Whether two pictures are the same, without printing them when not.
fn same(a: &[[u8; 3]], b: &[[u8; 3]]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a == b)
}

/// The one window inside `parent`, which has the size of the editor.
fn editor_window(screen: &Screen, parent: &Parent, size: EditorSize, what: &str) -> u32 {
    let children = screen.children(parent);
    assert_eq!(children.len(), 1, "{what}: one window inside the parent");
    assert_eq!(
        screen.size(children[0]),
        (size.width, size.height),
        "{what}: the window has the editor's size"
    );
    children[0]
}

/// Nothing of an editor is left: no window in `parent`, no descriptor, no
/// timer.
fn nothing_left(screen: &Screen, parent: &Parent, plug: &Plug, what: &str) {
    assert!(!plug.is_open(), "{what}");
    assert_eq!(plug.size(), None, "{what}");
    assert!(plug.fds().is_empty(), "{what}: a descriptor is left");
    assert_eq!(plug.next_timer(), None, "{what}: a timer is left");
    assert!(
        screen.children(parent).is_empty(),
        "{what}: a window is left"
    );
}

/// What the Mangue Duck editor, which this executable links, draws at scale
/// 1 in a window of no system, before anything has happened to it, and
/// where its depth knob is in it.
fn duck_drawn_without_a_window() -> (Vec<[u8; 3]>, (i32, i32)) {
    thread_local! {
        static OPENED: std::cell::RefCell<Option<HeadlessEditor>> =
            const { std::cell::RefCell::new(None) };
    }
    let spec = mangue_duck::Duck::new()
        .editor_spec()
        .on_headless_open(|editor| OPENED.with(|slot| *slot.borrow_mut() = Some(editor)));
    let host = std::rc::Rc::new(RecordingEditorHost::new());
    let (context, link) = EditorContext::attach(host);
    let parent = ParentWindow::win32(0x10).expect("not null");
    let mut editor = spec.open(parent, Some(1.0), context).expect("it opens");
    let ui = OPENED
        .with(|slot| slot.borrow_mut().take())
        .expect("the hook ran");
    editor.set_visible(true);
    ui.tick();
    let shown = ui.shown().expect("it shows a picture");
    let knob = ui
        .find(Role::Slider, "Depth")
        .expect("a depth knob")
        .bounds
        .center();
    let picture = shown
        .data()
        .chunks_exact(4)
        .map(|p| [p[0], p[1], p[2]])
        .collect();
    drop(editor);
    drop(link);
    (picture, (knob.x as i32, knob.y as i32))
}

// --- Tests ----------------------------------------------------------------------

/// Opens, draws, rescales, closes, and opens again twenty times the editor
/// of `plug`, which is `binary`'s plugin in one of the formats.
fn editor_through_its_life(screen: &Screen, binary: &Binary, mut plug: Plug) {
    let what = format!("{} ({})", binary.crate_name, plug.format());
    let size = binary.size;
    let double = EditorSize::new(size.width * 2, size.height * 2);
    let parent = screen.parent(size.width * 2 + 20, size.height * 2 + 20);
    nothing_left(screen, &parent, &plug, &what);

    // Opened at scale 1: its size, one window, and the host's loop.
    assert_eq!(plug.open(&parent, 1.0), Ok(size), "{what}");
    assert!(plug.is_open());
    assert_eq!(plug.size(), Some(size), "{what}");
    // An editor that is open is not opened again.
    assert!(plug.open(&parent, 1.0).is_err(), "{what}");
    assert!(plug.is_open(), "{what}");
    let child = editor_window(screen, &parent, size, &what);
    assert!(!plug.fds().is_empty(), "{what}: the connection is watched");
    assert!(plug.next_timer().is_some(), "{what}: frames have a timer");
    let first = drawn(screen, &mut plug, child, size);
    // No request for a size or a close while it draws.
    let quiet = run(&mut plug, Duration::from_millis(250));
    assert_eq!(quiet, [], "{what}");
    assert!(
        same(&screen.pixels(child, (size.width, size.height)), &first),
        "{what}: the picture changed with nothing happening"
    );

    // At scale 2 it asks for twice its size, and takes the application's
    // answer.
    plug.set_scale(2.0);
    let seen = run_until(&mut [&mut plug], |seen| {
        seen[0].contains(&Seen::Resize(double))
    });
    assert!(seen[0].contains(&Seen::Resize(double)), "{what}: {seen:?}");
    assert_eq!(plug.set_size(double), Some(double), "{what}");
    assert_eq!(plug.size(), Some(double), "{what}");
    let doubled = drawn(screen, &mut plug, child, double);
    assert_eq!(screen.size(child), (double.width, double.height), "{what}");
    assert_eq!(doubled.len(), first.len() * 4, "{what}");
    assert!(
        !same(&doubled[..first.len()], &first),
        "{what}: drawn again at the new scale"
    );

    // Closed: everything goes.
    plug.close();
    run(&mut plug, Duration::from_millis(50));
    nothing_left(screen, &parent, &plug, &what);
    plug.close();

    // Opened and closed twenty times, drawing the same picture each time.
    for round in 0..20 {
        let at = format!("{what}, round {round}");
        assert_eq!(plug.open(&parent, 1.0), Ok(size), "{at}");
        let child = editor_window(screen, &parent, size, &at);
        assert!(
            same(&drawn(screen, &mut plug, child, size), &first),
            "{at}: another picture than the first"
        );
        plug.close();
        nothing_left(screen, &parent, &plug, &at);
    }

    // Dropped with the editor open: the editor goes with it.
    assert_eq!(plug.open(&parent, 1.0), Ok(size), "{what}");
    let child = editor_window(screen, &parent, size, &what);
    drawn(screen, &mut plug, child, size);
    drop(plug);
    assert!(screen.children(&parent).is_empty(), "{what}: dropped");
    screen.destroy(&parent);
}

#[test]
#[ignore = "needs an X server: run under xvfb-run"]
fn the_editors_open_draw_rescale_close_and_reopen_in_both_formats() {
    let _alone = serial();
    let screen = Screen::new();
    for index in 0..PLUGINS.len() {
        let binary = Binary::load(index);
        for plug in binary.both() {
            editor_through_its_life(&screen, &binary, plug);
        }
    }
}

#[test]
#[ignore = "needs an X server: run under xvfb-run"]
fn the_editor_draws_what_it_draws_without_a_window() {
    let _alone = serial();
    let screen = Screen::new();
    let (expected, _) = duck_drawn_without_a_window();
    let binary = Binary::load(1);
    let size = binary.size;
    assert_eq!(expected.len(), (size.width * size.height) as usize);
    for mut plug in binary.both() {
        let parent = screen.parent(size.width + 20, size.height + 20);
        assert_eq!(plug.open(&parent, 1.0), Ok(size));
        let child = editor_window(&screen, &parent, size, "duck");
        let shown = drawn(&screen, &mut plug, child, size);
        let wrong = shown
            .iter()
            .zip(&expected)
            .filter(|(shown, expected)| shown != expected)
            .count();
        assert_eq!(
            wrong,
            0,
            "{}: pixels differ from the editor's own",
            plug.format()
        );
    }
}

/// Drags the knob of the editor in `child` up by 30 pixels from each of
/// `spots` in turn, until one is a knob, and returns what the editor
/// reported meanwhile.
///
/// The pointer is injected with XTEST; the application's loop runs between
/// the steps so that the editor hears each as it would.
fn drag(
    screen: &Screen,
    plug: &mut Plug,
    spots: &[(i32, i32)],
    mut after_drag: impl FnMut(&mut Plug) -> Vec<Seen>,
) -> Vec<Seen> {
    for &(x, y) in spots {
        let mut seen = Vec::new();
        screen.pointer(x, y);
        seen.extend(run(plug, Duration::from_millis(30)));
        screen.fake(BUTTON_PRESS, 1, 0, 0);
        seen.extend(run(plug, Duration::from_millis(30)));
        for step in 1..=6 {
            screen.pointer(x, y - 5 * step);
            seen.extend(run(plug, Duration::from_millis(20)));
        }
        screen.fake(BUTTON_RELEASE, 1, 0, 0);
        seen.extend(run(plug, Duration::from_millis(60)));
        seen.extend(after_drag(plug));
        seen.extend(run(plug, Duration::from_millis(20)));
        if seen.iter().any(|event| matches!(event, Seen::Begin(_))) {
            screen.fake(MOTION, 0, 1, 1);
            return seen;
        }
    }
    panic!("no knob at any of {spots:?}");
}

/// The one gesture in `seen`: the parameter and the last value it set.
fn gesture(seen: &[Seen]) -> (ParamId, f64) {
    let edits: Vec<&Seen> = seen
        .iter()
        .filter(|event| matches!(event, Seen::Begin(_) | Seen::Value(..) | Seen::End(_)))
        .collect();
    let (Some(Seen::Begin(param)), Some(last)) = (edits.first().copied(), edits.last()) else {
        panic!("a gesture begins first: {edits:?}");
    };
    assert_eq!(**last, Seen::End(*param), "{edits:?}");
    let values: Vec<f64> = edits
        .iter()
        .filter_map(|event| match **event {
            Seen::Value(of, value) => {
                assert_eq!(of, *param, "{edits:?}");
                Some(value)
            }
            _ => None,
        })
        .collect();
    (*param, *values.last().expect("a value inside the gesture"))
}

#[test]
#[ignore = "needs an X server: run under xvfb-run"]
fn a_drag_in_mangue_plucks_clap_editor_reaches_its_processor() {
    let _alone = serial();
    let screen = Screen::new();
    let binary = Binary::load(0);
    let size = binary.size;
    let Plug::Clap(mut plugin) = binary.clap() else {
        unreachable!()
    };
    let mut processor = plugin.activate(48_000.0, 256).expect("it activates");
    let mut plug = Plug::Clap(plugin);
    let parent = screen.parent(size.width + 20, size.height + 20);
    assert_eq!(plug.open(&parent, 1.0), Ok(size));
    let child = editor_window(&screen, &parent, size, "pluck");
    drawn(&screen, &mut plug, child, size);

    // Started, so that edits are sent while processing.
    let mut block = AudioBuffer::<f32>::new(2, 256);
    processor.process_with(&mut block, &ProcessContext::empty());

    // Six knobs in a row under the title, each 76 pixels wide: the second
    // one's middle, and around it.
    let mut reported = false;
    let seen = drag(
        &screen,
        &mut plug,
        &[(134, 96), (134, 80), (134, 112), (134, 70)],
        |_| {
            // The edit reaches the processor with the next block, which
            // reports it.
            processor.process_with(&mut block, &ProcessContext::empty());
            reported |= processor
                .output_events()
                .iter()
                .any(|event| matches!(event.kind, OutputKind::GestureBegin { .. }));
            Vec::new()
        },
    );
    let (param, value) = gesture(&seen);
    assert!(reported, "the processor reported the gesture");
    assert_eq!(plug.value(param), Some(value));
    drop(processor);
    plug.close();
    drop(plug);
}

#[test]
#[ignore = "needs an X server: run under xvfb-run"]
fn a_drag_in_mangue_ducks_clap_editor_reaches_it_by_a_flush() {
    let _alone = serial();
    let screen = Screen::new();
    let binary = Binary::load(1);
    let size = binary.size;
    let mut plug = binary.clap();
    let parent = screen.parent(size.width + 20, size.height + 20);
    assert_eq!(plug.open(&parent, 1.0), Ok(size));
    let child = editor_window(&screen, &parent, size, "duck");
    drawn(&screen, &mut plug, child, size);

    // The depth knob, where the same editor has it in a window of no
    // system, and around its middle.
    let (_, (x, y)) = duck_drawn_without_a_window();
    let default = {
        let Plug::Clap(plugin) = &plug else {
            unreachable!()
        };
        plugin
            .params()
            .iter()
            .map(|info| (info.id, plugin.param_value(info.id)))
            .collect::<Vec<_>>()
    };
    let seen = drag(
        &screen,
        &mut plug,
        &[(x, y), (x, y + 10), (x, y - 10)],
        |_| Vec::new(),
    );
    let (param, value) = gesture(&seen);
    let was = default
        .iter()
        .find(|(id, _)| *id == param)
        .and_then(|(_, value)| *value)
        .expect("a parameter the plugin lists");
    assert!(value > was, "the knob went up from {was} to {value}");
    assert_eq!(plug.value(param), Some(value));
    plug.close();
}

const RATE: f64 = 48_000.0;
const BLOCK: usize = 4_800;

/// One block of a constant 1.0 in, with the sidechain at full scale, which
/// Mangue Duck answers by ducking by its depth. Returns the first and the
/// last sample out of the first channel.
fn block(processor: &mut impl Processor<f32>) -> (f32, f32) {
    let events = EventBuffer::with_capacity(4);
    let transport = Transport::playing_at(120.0);
    let mut side = AudioBuffer::<f32>::new(2, BLOCK);
    let mut audio = AudioBuffer::<f32>::new(2, BLOCK);
    for channel in side.iter_channels_mut().chain(audio.iter_channels_mut()) {
        channel.fill(1.0);
    }
    let context = ProcessContext::new(&events, &transport).with_sidechain(&side);
    processor.process_with(&mut audio, &context);
    let out = audio.channel(0);
    (out[0], out[BLOCK - 1])
}

fn gain_of_db(db: f64) -> f32 {
    10f64.powf(db / 20.0) as f32
}

#[test]
#[ignore = "needs an X server: run under xvfb-run"]
fn a_drag_in_mangue_ducks_vst3_editor_reaches_the_hosted_processor() {
    let _alone = serial();
    let screen = Screen::new();
    let binary = Binary::load(1);
    let size = binary.size;
    let Plug::Vst3(mut plugin) = binary.vst3() else {
        unreachable!()
    };
    let depth = common::vst3_id(ParamId::from_name("depth"));
    let mut processor = plugin.activate(RATE, BLOCK).expect("it activates");
    plugin.pump();

    // Ducked by the default depth, 12 dB, once the follower settles.
    let mut settled = (0.0, 0.0);
    for _ in 0..5 {
        settled = block(&mut processor);
    }
    assert!((settled.1 - gain_of_db(-12.0)).abs() < 1e-4, "{settled:?}");

    let mut plug = Plug::Vst3(plugin);
    let parent = screen.parent(size.width + 20, size.height + 20);
    assert_eq!(plug.open(&parent, 1.0), Ok(size));
    let child = editor_window(&screen, &parent, size, "duck");
    drawn(&screen, &mut plug, child, size);

    // The depth knob, where the same editor has it in a window of no
    // system. The controller shows the edit at once; the processor hears it
    // from the first frame of the block after the host passes it on, which
    // `pump` does, and no sooner.
    let (_, (x, y)) = duck_drawn_without_a_window();
    let seen = drag(
        &screen,
        &mut plug,
        &[(x, y), (x, y + 10), (x, y - 10)],
        |_| Vec::new(),
    );
    let (param, value) = gesture(&seen);
    assert_eq!(param, depth, "{seen:?}");
    assert!(value > 0.4, "{value}");
    let Plug::Vst3(plugin) = &mut plug else {
        unreachable!()
    };
    let db = plugin
        .normalized_to_plain(depth, value)
        .expect("the plugin says what the value is");
    assert!(db > 12.0, "{db}");

    // The follower has settled, so the gain steps to the new depth at once.
    let after = block(&mut processor);
    let expected = gain_of_db(-db);
    assert!((after.0 - expected).abs() < 1e-4, "{after:?} for {db} dB");
    assert!((after.1 - expected).abs() < 1e-4, "{after:?} for {db} dB");

    plug.close();
    drop(processor);
    let Plug::Vst3(mut plugin) = plug else {
        unreachable!()
    };
    plugin.deactivate().expect("it deactivates");
    assert_eq!(plugin.lost_events(), 0);
}

#[test]
#[ignore = "needs an X server: run under xvfb-run"]
fn two_binaries_in_one_process_draw_and_edit_on_their_own() {
    let _alone = serial();
    let screen = Screen::new();
    let pluck = Binary::load(0);
    let duck = Binary::load(1);
    // Each format opens both at once, from the same two files.
    for format in 0..2 {
        let (mut first, mut second) = if format == 0 {
            (pluck.clap(), duck.clap())
        } else {
            (pluck.vst3(), duck.vst3())
        };
        let what = first.format();
        // Side by side: a window that is covered cannot be read back.
        let left = screen.parent(pluck.size.width + 20, pluck.size.height + 20);
        let right = screen.parent_at(
            (PARENT_AT.0, PARENT_AT.1 + pluck.size.height as i16 + 60),
            duck.size.width + 20,
            duck.size.height + 20,
        );
        assert_eq!(first.open(&left, 1.0), Ok(pluck.size), "{what}");
        assert_eq!(second.open(&right, 1.0), Ok(duck.size), "{what}");
        let first_child = editor_window(&screen, &left, pluck.size, what);
        let second_child = editor_window(&screen, &right, duck.size, what);
        // Both run from the one loop at once, and each draws its own.
        run_all(&mut [&mut first, &mut second], Duration::from_millis(300));
        let pluck_picture = drawn(&screen, &mut first, first_child, pluck.size);
        let duck_picture = drawn(&screen, &mut second, second_child, duck.size);
        assert_ne!(pluck_picture.len(), duck_picture.len());

        // An edit in one reaches the one, and not the other.
        let depth = second.param("depth");
        let depth_before = second.value(depth);
        let seen = drag(
            &screen,
            &mut first,
            &[(134, 96), (134, 80), (134, 112), (134, 70)],
            |_| Vec::new(),
        );
        let _ = gesture(&seen);
        let quiet = run(&mut second, Duration::from_millis(100));
        assert_eq!(quiet, [], "{what}: nothing came of the other editor");
        assert_eq!(second.value(depth), depth_before, "{what}");
        assert!(
            same(
                &screen.pixels(second_child, (duck.size.width, duck.size.height)),
                &duck_picture
            ),
            "{what}: the other editor's picture changed"
        );

        // Closed in either order, with the other still drawing.
        if format == 0 {
            first.close();
            run(&mut second, Duration::from_millis(100));
            second.close();
        } else {
            second.close();
            run(&mut first, Duration::from_millis(100));
            first.close();
        }
        nothing_left(&screen, &left, &first, what);
        nothing_left(&screen, &right, &second, what);
        screen.destroy(&left);
        screen.destroy(&right);
    }
}

#[test]
#[ignore = "needs an X server: run under xvfb-run"]
fn a_parent_destroyed_under_an_open_editor_is_survived() {
    let _alone = serial();
    let screen = Screen::new();
    let binary = Binary::load(0);
    let size = binary.size;
    for mut plug in binary.both() {
        let what = plug.format();
        let parent = screen.parent(size.width + 20, size.height + 20);
        assert_eq!(plug.open(&parent, 1.0), Ok(size), "{what}");
        let child = editor_window(&screen, &parent, size, what);
        drawn(&screen, &mut plug, child, size);

        // The application's window goes first, with the editor in it.
        screen.destroy(&parent);
        let seen = run(&mut plug, Duration::from_millis(300));
        if let Plug::Clap(_) = plug {
            // A CLAP plugin tells the host its editor is gone.
            assert!(seen.contains(&Seen::Closed), "{what}: {seen:?}");
        }
        plug.close();
        assert!(plug.fds().is_empty(), "{what}");
        assert_eq!(plug.next_timer(), None, "{what}");

        // And the plugin opens an editor again, in a new window.
        let again = screen.parent(size.width + 20, size.height + 20);
        assert_eq!(plug.open(&again, 1.0), Ok(size), "{what}");
        let child = editor_window(&screen, &again, size, what);
        drawn(&screen, &mut plug, child, size);
        plug.close();
        nothing_left(&screen, &again, &plug, what);
        screen.destroy(&again);
    }
}
