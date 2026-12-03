//! An interface in a real X11 application window, as a standalone program
//! runs it: its frames drawn from the application's loop and read back from
//! the server, a click injected with XTEST, and the window manager's
//! request to close.
//!
//! Ignored unless asked for; run it on a server nobody is using:
//!
//! ```sh
//! xvfb-run -a cargo test -p manguebyte-gui --test x11_app_window -- --ignored
//! ```

#![cfg(target_os = "linux")]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use manguebyte_gfx::{Color, Pixmap, Scene, Size};
use manguebyte_gui::open_app_window;
use manguebyte_ui::access::{AccessNode, Role};
use manguebyte_ui::{AccessCx, Event, EventCx, Handled, MeasureCx, PaintCx, Theme, Widget};
use manguebyte_window::{App, AppWindowOptions, RunEnd, TimerId};
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{ClientMessageEvent, ConnectionExt as _, EventMask, ImageFormat};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

const BEFORE: Color = Color::rgb(30, 160, 90);
const AFTER: Color = Color::rgb(200, 40, 70);

/// Fills the window in one colour, and in another once pressed.
struct Button {
    presses: Arc<AtomicUsize>,
}

impl Widget for Button {
    fn access(&self, _cx: &AccessCx<'_>) -> AccessNode {
        AccessNode::new(Role::Button, "Colour")
    }

    fn measure(&mut self, _cx: &MeasureCx<'_>) -> Size {
        Size::new(10.0, 10.0)
    }

    fn paint(&mut self, cx: &PaintCx<'_>, scene: &mut Scene) {
        let pressed = self.presses.load(Ordering::SeqCst) > 0;
        scene.fill(cx.rect(), if pressed { AFTER } else { BEFORE });
    }

    fn event(&mut self, cx: &mut EventCx<'_>, event: &Event) -> Handled {
        if let Event::PointerDown { .. } = event {
            self.presses.fetch_add(1, Ordering::SeqCst);
            cx.request_paint();
            return Handled::Yes;
        }
        Handled::No
    }
}

/// Runs the loop of `app` until `done`.
#[track_caller]
fn run_until(app: &App, what: &str, mut done: impl FnMut() -> bool + 'static) {
    let end = Instant::now() + Duration::from_secs(10);
    app.set_timer(TimerId(1), 5, move |app: &App| {
        if done() || Instant::now() >= end {
            app.quit();
        }
    })
    .expect("a timer");
    let ran = app.run().expect("the loop runs");
    app.kill_timer(TimerId(1));
    assert!(
        ran == RunEnd::LastWindowClosed || Instant::now() < end,
        "no {what}"
    );
}

/// The red, green and blue the server shows at `(x, y)` of `window`.
fn pixel(server: &RustConnection, window: u32, x: i16, y: i16) -> [u8; 3] {
    let image = server
        .get_image(ImageFormat::Z_PIXMAP, window, x, y, 1, 1, !0)
        .expect("request")
        .reply()
        .expect("the window is on the screen");
    [image.data[2], image.data[1], image.data[0]]
}

fn shown(color: Color) -> [u8; 3] {
    let mut pixels = Pixmap::new(1, 1).expect("small");
    pixels.fill(color);
    let [r, g, b, _] = pixels.pixel(0, 0).expect("one pixel").to_array();
    [r, g, b]
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn an_interface_in_an_application_window_draws_takes_a_click_and_closes() {
    let (server, screen) = RustConnection::connect(None).expect("an X server");
    let root = server.setup().roots[screen].root;
    let app = App::new().expect("an X server");
    let presses = Arc::new(AtomicUsize::new(0));
    let editor = open_app_window(
        &app,
        AppWindowOptions::new("Colour", Size::new(160.0, 100.0)),
        Theme::default(),
        None,
        Button {
            presses: Arc::clone(&presses),
        },
    )
    .expect("an application window");
    let window = editor.window();
    assert!(window.accepts_drops(), "an interface takes drops");
    let id = u32::try_from(window.raw_handle().expect("open")).expect("an X id");
    let ask = Arc::new(server);

    // Frames come from the window's timer on the application's loop.
    let server = Arc::clone(&ask);
    run_until(&app, "the first frame", move || {
        [(2, 2), (150, 90), (80, 50)]
            .iter()
            .all(|&(x, y)| pixel(&server, id, x, y) == shown(BEFORE))
    });

    let at = ask
        .translate_coordinates(id, root, 40, 30)
        .expect("request")
        .reply()
        .expect("a window");
    // Motion, then the first button down and up.
    for (kind, detail) in [(6, 0), (4, 1), (5, 1)] {
        ask.xtest_fake_input(kind, detail, 0, root, at.dst_x, at.dst_y, 0)
            .expect("request")
            .check()
            .expect("XTEST");
    }
    let server = Arc::clone(&ask);
    run_until(&app, "the click's frame", move || {
        pixel(&server, id, 150, 90) == shown(AFTER)
    });
    assert_eq!(presses.load(Ordering::SeqCst), 1);

    // The window manager asks it to close: no answer was set, so it does.
    let atom = |name: &str| {
        ask.intern_atom(false, name.as_bytes())
            .expect("request")
            .reply()
            .expect("an atom")
            .atom
    };
    let message = ClientMessageEvent::new(
        32,
        id,
        atom("WM_PROTOCOLS"),
        [atom("WM_DELETE_WINDOW"), 0, 0, 0, 0],
    );
    ask.send_event(false, id, EventMask::NO_EVENT, message)
        .expect("request");
    ask.flush().expect("connected");
    assert_eq!(app.run(), Ok(RunEnd::LastWindowClosed));
    assert!(!editor.is_open());
}
