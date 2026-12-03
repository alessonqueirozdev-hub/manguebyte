//! The X11 backend (Linux): a plugin editor's window inside a host's X
//! window, driven by the host's loop (ADR 0028, part 1), and an
//! application's own top-level windows, driven by [`App::run`]
//! (part 4).
//!
//! It speaks the X11 protocol through x11rb's own connection, so neither
//! libX11 nor libxcb is needed: the core protocol, and the XKB extension
//! for the keyboard. Each window has to itself a connection to the server
//! `DISPLAY` names, which closes with it; an application has one more, for
//! the clipboard.
//!
//! [`App::run`]: crate::App::run
//!
//! # The host's loop
//!
//! A child window has no thread and no loop of its own. It registers the
//! connection's descriptor with the host
//! ([`EditorContext::watch_fd`]) and reads what the server sent each time
//! the host says there is something; where the host watches no descriptor,
//! a timer of the host's reads about every 16 ms instead. A window's own
//! timers are timers of the host's, so a host without them refuses
//! [`set_timer`](crate::Window::set_timer). Where the host offers neither,
//! no window opens ([`WindowError::NoHostLoop`]).
//!
//! # The application's loop
//!
//! [`App::run`](crate::App::run) waits, with `poll`, until the server says
//! something on the connection of a window or of the clipboard, or a timer
//! is due, and handles one of them: a window's events, the requests for the
//! clipboard, or one timer's tick. A window's timers and the application's
//! tick only while the loop runs, no sooner than asked and not made up when
//! late. [`App::new`](crate::App::new) fails where no server answers.
//!
//! Requests that wait for the server's reply, and writes the server is slow
//! to take, can leave events read from the socket but not yet handled, with
//! nothing more to make the descriptor readable. Whenever that may have
//! happened outside a turn of the host's loop, the window sends itself a
//! message, which does.
//!
//! # What it does
//!
//! - The window is made with the screen's 24-bit TrueColor visual whatever
//!   its parent's, so alpha is ignored and a pixel shows as its
//!   premultiplied colour over black. Presenting sends the damaged
//!   rectangles of the back buffer with `PutImage`, cut into as many
//!   requests as the server's request limit needs; an expose is answered
//!   from the back buffer. A side is at least one pixel, as X11 requires.
//! - The scale is the `Xft.dpi` resource over 96, read from the root
//!   window of the first screen and followed when it changes.
//! - The server holds the pointer from the first button down to the last
//!   button up (X11's implicit grab). A drag is cancelled when the window
//!   goes out of sight, as when it or a parent is unmapped: the window
//!   learns of that from the pointer or the keyboard leaving it, or from a
//!   move with no button held. Buttons 4 to 7 are wheel notches. Clicks are
//!   counted with a 500 ms interval and a 4 by 4 pixel box, as the core
//!   protocol has no setting for them.
//! - Keys are read through the server's keyboard map, which is fetched
//!   again when it changes: the layout in use (of the first two), Shift,
//!   Caps Lock, AltGr, Num Lock, and the repeats of a held key (XKB's
//!   detectable auto-repeat). Dead keys, input methods and the older
//!   keysyms of non-Latin alphabets give no text yet.
//! - A key held when its release may go elsewhere is reported released, with
//!   no modifiers: when the keyboard goes to another window or to a client
//!   that grabs it, and when the pointer leaves a window that had the keys
//!   only for being under it. A grab also takes the focus the window
//!   reports until it ends. This goes by the server's focus and pointer
//!   notices, and some grabs bring the window none: one on the window
//!   itself, and, for keys that came for the pointer's sake, one on the
//!   window with the keyboard or an ancestor of it.
//! - A key or wheel notch a child window's handler does not use (neither
//!   the key nor the character it types) is sent on towards the parent
//!   window with `SendEvent`; one that comes back is dropped.
//! - A child window has no clipboard, drag and drop or file dialogs.
//!
//! # Application windows
//!
//! - A top-level window of the screen `DISPLAY` names, with its title in
//!   `_NET_WM_NAME` (UTF-8) and `WM_NAME`, `WM_CLASS` from the program's
//!   file name, its limits in `WM_NORMAL_HINTS` (a window the person may
//!   not resize has its size as both), and `WM_DELETE_WINDOW` in
//!   `WM_PROTOCOLS`. The window manager's request to close it is
//!   [`Event::CloseRequested`](crate::Event::CloseRequested) and nothing
//!   else. The window manager keeps the limits for the person;
//!   [`resize`](crate::Window::resize) keeps within them itself. A window
//!   shown without activation says so with a `_NET_WM_USER_TIME` of 0.
//!   Its icon is what [`set_icon`](crate::Window::set_icon) writes to
//!   `_NET_WM_ICON`; there is none until then.
//! - A new `Xft.dpi` changes the scale, then the window keeps its logical
//!   size, within its limits.
//! - The clipboard is the `CLIPBOARD` selection, which the application owns
//!   after writing: it hands the text to whoever asks, as `UTF8_STRING`,
//!   the `text/plain` types, `TEXT` or `STRING` (Latin-1), a piece at a
//!   time (`INCR`) when it is longer than 64 KiB, while the loop runs or
//!   the clipboard is used. X11 keeps no copy: the text goes with the
//!   application, as no clipboard manager is asked to keep it. A read asks
//!   the owner for `UTF8_STRING`, else `STRING`, takes pieces too, reads at
//!   most [`MAX_CLIPBOARD_UNITS`](crate::MAX_CLIPBOARD_UNITS) UTF-16
//!   units, and gives up when the owner says nothing for 2 s, or after 10 s
//!   in all. The thread waits meanwhile, so another [`App`](crate::App) on
//!   the same thread cannot answer. Only text is offered and taken, and not
//!   the primary selection.
//! - A window made to take drops says it speaks XDND 5 and takes drags from
//!   other programs: the files of a `text/uri-list` on this machine (at
//!   most [`MAX_DRAGGED_FILES`](crate::MAX_DRAGGED_FILES), from at most
//!   4 MiB of list) and the text. The window cannot be a source of drags.
//!
//! # File dialogs
//!
//! An application window's `open_files`, `pick_folder` and `save_file` ask
//! the XDG desktop portal (`org.freedesktop.portal.FileChooser`) over the
//! person's session bus, with a small D-Bus client of the crate's own
//! ([`crate::dbus`], `dialog.rs`; ADR 0030): one connection for each
//! dialog, closed when it ends, through `DBUS_SESSION_BUS_ADDRESS` or else
//! `$XDG_RUNTIME_DIR/bus`. The parent is `x11:<xid>`, the dialog is modal,
//! filters are written to match whatever the case of the letters, and a
//! name saved with no extension gets the first filter's, unless that file
//! exists. Where there is no session bus, no portal or no file chooser
//! behind it, the call fails with [`WindowError::DialogService`], saying
//! which; nothing is tried instead.
//!
//! The call runs the application's loop until the person answers: the
//! other windows, the clipboard and the application's timers go on, and the
//! window takes no pointer or key input, close request or drag meanwhile
//! (what it held ends when the dialog opens: a drag of the pointer, held
//! keys, and files or text being dragged over it, which are refused). Escape and
//! closing the dialog are a cancel. If the window is closed, or the
//! application asked to quit, the dialog is closed with them and the call
//! returns `None` at once; if the portal has not named the request yet, the
//! application keeps it and closes it when the portal does (the end of
//! `App::run` waits at most 5 s for that). A child window cannot wait without stopping its host's
//! loop, so its dialogs are [`WindowError::Unavailable`].
//!
//! # What it does to the process, and what it does not
//!
//! No statics, threads, hooks or process-wide settings, and no name of its
//! own given to the server: a child window interns no atom, and an
//! application only standard ones. It reads `DISPLAY`, `XAUTHORITY` and
//! `HOME` to connect; an application window also reads the program's file
//! name and, for a drop, the machine's name, and to show a file dialog
//! `DBUS_SESSION_BUS_ADDRESS` and `XDG_RUNTIME_DIR`. A dialog connects to
//! the session bus for as long as it is open (or, closed before the portal
//! named it, until the portal does), and nothing more is kept.
//! On the server it selects
//! `PropertyNotify` on the root
//! window and turns on XKB's detectable auto-repeat, both for its own
//! connection only; for a paste of large text or a drag it also selects
//! events on the other program's window, for its own connection, and stops
//! afterwards. Writes never raise `SIGPIPE`. All of it is safe code.
//!
//! The calls that wait for the server (opening, resizing, and reading the
//! keyboard map or the resources again) wait without a time limit, as the
//! libraries of X do. Setting up a dialog's connection to the session bus
//! waits at most 5 seconds, and the portal 25 seconds to say which request
//! it made; the person is waited for as long as it takes.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::num::NonZeroU32;
use std::os::fd::AsRawFd;
use std::rc::{Rc, Weak};

use manguebyte_gfx::IRect;
use manguebyte_plugin::editor::{EditorContext, LoopHandle, LoopToken};
use x11rb::connection::{Connection as _, RequestConnection as _};
use x11rb::protocol::Event as XEvent;
use x11rb::protocol::xkb::{
    ConnectionExt as _, EventType, MapPart, PerClientFlag, SelectEventsAux,
};
use x11rb::protocol::xproto::{
    AtomEnum, BackPixmap, ButtonPressEvent, ClientMessageEvent, ColormapAlloc, ConfigureWindowAux,
    ConnectionExt as _, CreateGCAux, CreateWindowAux, EventMask, Gravity, ImageFormat, ImageOrder,
    InputFocus, KeyPressEvent, MapState, NotifyDetail, NotifyMode, Screen, VisualClass,
    WindowClass,
};
use x11rb::{CURRENT_TIME, NONE};

use crate::damage::Damage;
use crate::dispatch::{Origin, WindowHandler, drop_quietly};
use crate::event::{Button, Handled, PhysicalPoint, PhysicalSize, RawInput, TimerId, WHEEL_DELTA};
use crate::pixels::BackBuffer;
use crate::window::{Inner, Platform, WindowError, WindowOptions};

pub(crate) mod app;
mod clipboard;
mod connect;
mod dialog;
mod image;
mod keyboard;
mod resources;
mod selection;
mod toplevel;
mod wait;
mod xdnd;

use app::Timers;
use connect::Connection;
use keyboard::Keyboard;
use toplevel::TopLevel;
pub(crate) use toplevel::open_top_level;

/// How often the connection is read when the host watches no descriptor, in
/// milliseconds.
const POLL_PERIOD_MS: u32 = 16;

/// The most events handled in one turn of the host's loop, so that a server
/// that never stops talking cannot keep the loop to itself.
const EVENTS_PER_TURN: usize = 512;

/// The most keys and wheel notches that wait for the handler's answer, and
/// the most passed on that are remembered.
const REMEMBERED: usize = 64;

/// The bits of an event's state for the three buttons a window reports.
const BUTTONS_HELD: u16 = 0x100 | 0x200 | 0x400;

/// `SendEvent` marks what it sends with the top bit of the event's type.
const SENT: u8 = 0x80;

/// The events every window asks for.
fn window_events() -> EventMask {
    EventMask::KEY_PRESS
        | EventMask::KEY_RELEASE
        | EventMask::BUTTON_PRESS
        | EventMask::BUTTON_RELEASE
        | EventMask::LEAVE_WINDOW
        | EventMask::POINTER_MOTION
        | EventMask::EXPOSURE
        | EventMask::STRUCTURE_NOTIFY
        | EventMask::FOCUS_CHANGE
}

/// A key or wheel notch the handler has not finished with, kept so that it
/// can go on to the parent.
struct Passable {
    id: usize,
    event: KeyPressEvent,
    /// How many answers are still to come: the key's and its character's.
    waiting: u8,
    used: bool,
}

/// What reads a window's connection and runs its timers.
enum Driver {
    /// The host of a child window.
    Host(EditorContext),
    /// The loop of an application window's application, which waits on the
    /// window's connection itself.
    App(Weak<Timers>),
}

impl Driver {
    fn every(&self, period_ms: u32, tick: impl FnMut() + 'static) -> Option<Registration> {
        match self {
            Driver::Host(context) => context.every(period_ms, tick).map(Registration::host),
            Driver::App(timers) => {
                let token = timers.upgrade()?.every(period_ms, Box::new(tick));
                Some(Registration {
                    _host: None,
                    _app: Some(AppTimer {
                        timers: timers.clone(),
                        token,
                    }),
                })
            }
        }
    }
}

/// A watch or a timer, cancelled when dropped.
struct Registration {
    _host: Option<LoopHandle>,
    _app: Option<AppTimer>,
}

impl Registration {
    fn host(handle: LoopHandle) -> Registration {
        Registration {
            _host: Some(handle),
            _app: None,
        }
    }
}

/// A window's timer on its application's loop.
struct AppTimer {
    timers: Weak<Timers>,
    token: LoopToken,
}

impl Drop for AppTimer {
    fn drop(&mut self) {
        if let Some(timers) = self.timers.upgrade() {
            timers.cancel(self.token);
        }
    }
}

/// The X11 side of a window.
pub(crate) struct X11Platform {
    connection: Connection,
    /// The window's id, or 0 once it is gone.
    window: Cell<u32>,
    parent: u32,
    /// The root of the first screen, where the resources are.
    resources_root: u32,
    graphics: u32,
    /// Whether the server wants the most significant byte first.
    reversed: bool,
    /// The most bytes one request may have.
    max_request: usize,
    /// Rows on their way to the server.
    rows: RefCell<Vec<u8>>,
    keyboard: RefCell<Keyboard>,
    /// The keys down, in the order they went down: each keycode with the
    /// key it was last reported as.
    held: RefCell<Vec<(u8, crate::Key)>>,
    driver: Driver,
    /// What an application window has besides; `None` for a child window.
    top: Option<TopLevel>,
    /// The shared state, for the loop's callbacks.
    me: RefCell<Weak<Inner>>,
    /// The host's watch on the descriptor, or the timer that reads instead.
    reading: RefCell<Option<Registration>>,
    timers: RefCell<Vec<(TimerId, Registration)>>,
    /// Events read and not yet handled.
    backlog: RefCell<VecDeque<XEvent>>,
    /// How many turns of the host's loop are being handled, one inside
    /// another.
    turns: Cell<u32>,
    /// Whether a message to ourselves is on its way.
    waking: Cell<bool>,
    /// How many file dialogs of the window are open: while one is, the
    /// window takes no input, as a disabled window on Win32 takes none.
    modal: Cell<u32>,
    mapped: Cell<bool>,
    /// Damage was announced and the handler is still to be asked.
    paint_wanted: Cell<bool>,
    /// What the server said it lost, until the last of a run of exposes.
    exposed: Cell<Damage>,
    /// Where the window is in its parent.
    offset: Cell<(i16, i16)>,
    next_passable: Cell<usize>,
    passable: RefCell<VecDeque<Passable>>,
    /// The type, key or button, and time of what was passed on.
    passed: RefCell<VecDeque<(u8, u8, u32)>>,
}

/// Counts a turn for as long as it lives, however it ends.
struct Turn<'a>(&'a Cell<u32>);

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        self.0.set(self.0.get().saturating_sub(1));
    }
}

/// The failure of `call`, which the server refused or never answered.
fn refused(call: &'static str) -> WindowError {
    WindowError::Platform { call, code: 0 }
}

/// A side as the server takes it: at least one pixel.
fn side(pixels: u32) -> u32 {
    pixels.clamp(1, u32::from(u16::MAX))
}

/// The screen's 24-bit TrueColor visual whose red is the high byte, the root's
/// own if it is one.
fn visual(screen: &Screen) -> Option<u32> {
    let fits = |depth: u8| {
        screen
            .allowed_depths
            .iter()
            .filter(move |allowed| allowed.depth == depth)
            .flat_map(|allowed| allowed.visuals.iter())
            .filter(|visual| {
                visual.class == VisualClass::TRUE_COLOR
                    && visual.red_mask == 0x00FF_0000
                    && visual.green_mask == 0x0000_FF00
                    && visual.blue_mask == 0x0000_00FF
            })
    };
    fits(24)
        .find(|visual| visual.visual_id == screen.root_visual)
        .or_else(|| fits(24).next())
        .map(|visual| visual.visual_id)
}

/// The server's keyboard map now.
fn keyboard_map(connection: &Connection) -> Result<Keyboard, WindowError> {
    let setup = connection.setup();
    let first = setup.min_keycode;
    let count = setup.max_keycode.saturating_sub(first).saturating_add(1);
    let map = connection
        .get_keyboard_mapping(first, count)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .ok_or_else(|| refused("GetKeyboardMapping"))?;
    let modifiers = connection
        .get_modifier_mapping()
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .ok_or_else(|| refused("GetModifierMapping"))?;
    Ok(Keyboard::new(
        first,
        map.keysyms_per_keycode,
        map.keysyms,
        &modifiers.keycodes,
    ))
}

/// The scale the resources on `root` ask for now.
fn resource_scale(connection: &Connection, root: u32) -> f64 {
    connection
        .get_property(
            false,
            root,
            AtomEnum::RESOURCE_MANAGER,
            AtomEnum::STRING,
            0,
            // In units of four bytes: a megabyte of resources at most.
            1 << 18,
        )
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .map_or(1.0, |property| resources::scale(&property.value))
}

/// The XKB name for the keyboard the core protocol speaks of.
const CORE_KEYBOARD: u16 = 0x100;

/// Sets the connection up with XKB, where the server has it: a held key's
/// repeats then come as presses alone, with no release between them, and
/// the connection is told when the keyboard map changes. Both are choices of
/// this connection only. A server without XKB sends releases between the
/// repeats, and the core protocol's own notice of a new map.
fn use_xkb(connection: &Connection) {
    let supported = connection
        .xkb_use_extension(1, 0)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .is_some_and(|reply| reply.supported);
    if !supported {
        return;
    }
    let flag = PerClientFlag::DETECTABLE_AUTO_REPEAT;
    let none = 0u32.into();
    if let Ok(cookie) = connection.xkb_per_client_flags(CORE_KEYBOARD, flag, flag, none, none, none)
    {
        // Waited for, so that no key arrives before it holds.
        let _ = cookie.reply();
    }
    // A client of XKB hears of a new map through XKB.
    let parts = MapPart::KEY_TYPES | MapPart::KEY_SYMS | MapPart::MODIFIER_MAP;
    let _ = connection.xkb_select_events(
        CORE_KEYBOARD,
        0u16.into(),
        EventType::NEW_KEYBOARD_NOTIFY | EventType::MAP_NOTIFY,
        parts,
        parts,
        &SelectEventsAux::new(),
    );
}

/// Where a window is made.
struct Place {
    /// The root of the screen it goes on.
    root: u32,
    parent: u32,
    events: EventMask,
    /// Where in its parent, or its corner.
    at: Option<PhysicalPoint>,
}

/// A window just made on the server, and what making it learnt.
struct Made {
    window: u32,
    graphics: u32,
    /// The root of the first screen, where the resources are.
    resources_root: u32,
    reversed: bool,
    max_request: usize,
    size: PhysicalSize,
    /// The scale the resources ask for.
    scale: f64,
    keyboard: Keyboard,
}

/// Makes a window of the size `size_at` gives for the system's scale, and
/// what draws in it. Dropping the connection destroys whatever was made on
/// it, so a failure leaves nothing on the server.
fn make(
    connection: &Connection,
    place: Place,
    size_at: impl FnOnce(f64) -> PhysicalSize,
) -> Result<Made, WindowError> {
    let setup = connection.setup();
    let screen = setup
        .roots
        .iter()
        .find(|screen| screen.root == place.root)
        .ok_or(WindowError::InvalidParent("on no screen of this server"))?;
    let visual = visual(screen)
        .filter(|_| {
            setup
                .pixmap_formats
                .iter()
                .any(|format| format.depth == 24 && format.bits_per_pixel == 32)
        })
        .ok_or_else(|| refused("finding a 24-bit TrueColor visual"))?;
    let resources_root = setup.roots.first().map_or(place.root, |screen| screen.root);
    let reversed = setup.image_byte_order == ImageOrder::MSB_FIRST;
    let root = screen.root;
    let (root_visual, default_colormap) = (screen.root_visual, screen.default_colormap);

    let id = || connection.generate_id().map_err(|_| refused("generate_id"));
    // The resources are watched before they are read, so no change is lost.
    connection
        .change_window_attributes(
            resources_root,
            &x11rb::protocol::xproto::ChangeWindowAttributesAux::new()
                .event_mask(EventMask::PROPERTY_CHANGE),
        )
        .ok()
        .and_then(|cookie| cookie.check().ok())
        .ok_or_else(|| refused("ChangeWindowAttributes"))?;
    let scale = resource_scale(connection, resources_root);
    let size = size_at(scale);
    let colormap = if visual == root_visual {
        default_colormap
    } else {
        let colormap = id()?;
        connection
            .create_colormap(ColormapAlloc::NONE, colormap, root, visual)
            .map_err(|_| refused("CreateColormap"))?;
        colormap
    };
    let window = id()?;
    // A border and a colormap of our own, so that a parent of another depth
    // is no mismatch; no background, so nothing is cleared before the back
    // buffer is copied.
    let aux = CreateWindowAux::new()
        .background_pixmap(BackPixmap::NONE)
        .border_pixel(0)
        .bit_gravity(Gravity::NORTH_WEST)
        .colormap(colormap)
        .event_mask(place.events);
    let at = place.at.unwrap_or(PhysicalPoint::new(0, 0));
    let coordinate = |v: i32| v.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
    connection
        .create_window(
            24,
            window,
            place.parent,
            coordinate(at.x),
            coordinate(at.y),
            // Both are within a u16.
            side(size.width) as u16,
            side(size.height) as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            visual,
            &aux,
        )
        .ok()
        .and_then(|cookie| cookie.check().ok())
        .ok_or_else(|| refused("CreateWindow"))?;
    let graphics = id()?;
    connection
        .create_gc(graphics, window, &CreateGCAux::new().graphics_exposures(0))
        .ok()
        .and_then(|cookie| cookie.check().ok())
        .ok_or_else(|| refused("CreateGC"))?;
    use_xkb(connection);
    let keyboard = keyboard_map(connection)?;
    Ok(Made {
        window,
        graphics,
        resources_root,
        reversed,
        max_request: connection.maximum_request_bytes(),
        size: PhysicalSize::new(side(size.width), side(size.height)),
        scale,
        keyboard,
    })
}

/// Makes a window inside the X window `parent`, driven by the host's loop in
/// `context`.
pub(crate) fn open(
    parent: NonZeroU32,
    options: &WindowOptions,
    context: &EditorContext,
    handler: Box<dyn WindowHandler>,
) -> Result<Rc<Inner>, WindowError> {
    if !context.has_host_loop() {
        return Err(WindowError::NoHostLoop);
    }
    let parent = parent.get();
    let (connection, _) = connect::connect()?;
    let geometry = connection
        .get_geometry(parent)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .ok_or(WindowError::InvalidParent("not a window"))?;
    let attributes = connection
        .get_window_attributes(parent)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .ok_or(WindowError::InvalidParent("not a window"))?;
    if attributes.class == WindowClass::INPUT_ONLY {
        return Err(WindowError::InvalidParent("an input-only window"));
    }
    let made = make(
        &connection,
        Place {
            root: geometry.root,
            parent,
            events: window_events(),
            at: None,
        },
        |_| options.size,
    )?;
    let scale = made.scale;

    let driver = Driver::Host(context.clone());
    let platform = X11Platform::new(connection, made, parent, driver, None);
    let inner = Rc::new(Inner::new(Platform::X11(platform), options, handler));
    let Platform::X11(platform) = &inner.platform else {
        unreachable!("made just above");
    };
    *platform.me.borrow_mut() = Rc::downgrade(&inner);
    // The starting size and scale: no event for them.
    inner.quiet.set(true);
    inner.init_system_scale(scale);
    inner.on_size(PhysicalSize::new(
        side(options.size.width),
        side(options.size.height),
    ));
    inner.quiet.set(false);

    if let Err(error) = platform.start_reading() {
        // Nobody had the window yet: its handler hears nothing of its end.
        if let Some(handler) = inner.dispatcher().retire() {
            drop_quietly(handler);
        }
        platform.destroy();
        return Err(error);
    }
    if options.visible {
        platform.set_visible(true);
    }
    platform.settle();
    Ok(inner)
}

impl X11Platform {
    fn new(
        connection: Connection,
        made: Made,
        parent: u32,
        driver: Driver,
        top: Option<TopLevel>,
    ) -> X11Platform {
        X11Platform {
            connection,
            window: Cell::new(made.window),
            parent,
            resources_root: made.resources_root,
            graphics: made.graphics,
            reversed: made.reversed,
            max_request: made.max_request,
            rows: RefCell::new(Vec::new()),
            keyboard: RefCell::new(made.keyboard),
            held: RefCell::new(Vec::new()),
            driver,
            top,
            me: RefCell::new(Weak::new()),
            reading: RefCell::new(None),
            timers: RefCell::new(Vec::new()),
            backlog: RefCell::new(VecDeque::new()),
            turns: Cell::new(0),
            waking: Cell::new(false),
            modal: Cell::new(0),
            mapped: Cell::new(false),
            paint_wanted: Cell::new(false),
            exposed: Cell::new(Damage::new()),
            offset: Cell::new((0, 0)),
            next_passable: Cell::new(1),
            passable: RefCell::new(VecDeque::new()),
            passed: RefCell::new(VecDeque::new()),
        }
    }

    /// The window's id, while it exists.
    fn id(&self) -> Option<u32> {
        let window = self.window.get();
        (window != 0).then_some(window)
    }

    pub(crate) fn handle(&self) -> Option<usize> {
        self.id().and_then(|window| usize::try_from(window).ok())
    }

    /// Has the host's loop read the connection: by watching its descriptor,
    /// or else on a timer. An application's loop reads it without being
    /// asked.
    fn start_reading(&self) -> Result<(), WindowError> {
        let Driver::Host(context) = &self.driver else {
            return Ok(());
        };
        let me = self.me.borrow().clone();
        let ready = move || {
            if let Some(inner) = me.upgrade() {
                if let Platform::X11(platform) = &inner.platform {
                    platform.turn(&inner, || {});
                }
            }
        };
        let fd = self.connection.stream().as_raw_fd();
        let reading = context
            .watch_fd(fd, ready.clone())
            .or_else(|| context.every(POLL_PERIOD_MS, ready));
        let reading = reading.ok_or(WindowError::NoHostLoop)?;
        *self.reading.borrow_mut() = Some(Registration::host(reading));
        Ok(())
    }

    /// Cancels everything registered on the loop. The handles are
    /// dropped with nothing borrowed, as cancelling drops callbacks.
    fn stop_reading(&self) {
        let reading = self.reading.borrow_mut().take();
        let timers = std::mem::take(&mut *self.timers.borrow_mut());
        drop(reading);
        drop(timers);
    }

    /// One turn of the loop: `first`, then what the server sent, then the
    /// paint that is due. An application asked to quit stops after the
    /// event being handled.
    fn turn(&self, inner: &Inner, first: impl FnOnce()) -> usize {
        let mut handled = 0;
        {
            self.turns.set(self.turns.get().saturating_add(1));
            let _turn = Turn(&self.turns);
            first();
            while handled < EVENTS_PER_TURN && inner.is_open() && !inner.quitting() {
                let Some(event) = self.next_event(inner) else {
                    break;
                };
                self.event(inner, event);
                handled += 1;
            }
            if self.paint_wanted.get() && self.mapped.get() && !inner.quitting() {
                self.paint_wanted.set(false);
                inner.paint_request();
            }
        }
        if self.turns.get() == 0 {
            self.settle();
        }
        handled
    }

    /// Reads one event from the connection without waiting. Our own message
    /// to ourselves is noted and left out.
    fn read(&self) -> Result<Option<XEvent>, ()> {
        loop {
            match self.connection.poll_for_event() {
                Ok(Some(XEvent::ClientMessage(message))) if self.is_wake(&message) => {
                    self.waking.set(false);
                }
                Ok(event) => return Ok(event),
                Err(_) => return Err(()),
            }
        }
    }

    /// The next event to handle, if there is one. A connection that failed
    /// closes the window.
    fn next_event(&self, inner: &Inner) -> Option<XEvent> {
        let waiting = self.backlog.borrow_mut().pop_front();
        if waiting.is_some() {
            return waiting;
        }
        match self.read() {
            Ok(event) => event,
            Err(()) => {
                self.gone(inner);
                None
            }
        }
    }

    /// After requests made outside a turn, or at the end of one: sends them,
    /// and makes sure that anything already read gets a turn.
    fn settle(&self) {
        if self.turns.get() != 0 || self.id().is_none() {
            return;
        }
        // A failure shows at the next read, in a turn.
        let _ = self.connection.flush();
        let woken_before = self.waking.get();
        // Everything read so far goes to the backlog; a connection that
        // failed is readable, and the next turn finds out.
        while let Ok(Some(event)) = self.read() {
            self.backlog.borrow_mut().push_back(event);
        }
        // A message that was read here will not make the descriptor
        // readable any more.
        let swallowed = woken_before && !self.waking.get();
        let due = self.paint_wanted.get() && self.mapped.get();
        if swallowed || due || !self.backlog.borrow().is_empty() {
            self.wake();
        }
    }

    /// Sends ourselves a message, unless one is on its way, so that the
    /// descriptor becomes readable and the host gives us a turn.
    fn wake(&self) {
        let Some(window) = self.id() else { return };
        if self.waking.replace(true) {
            return;
        }
        // A predefined atom as the type: the backend gives the server no
        // name of its own.
        let message = ClientMessageEvent::new(32, window, AtomEnum::INTEGER, [window, 0, 0, 0, 0]);
        // With no event mask the event goes to the window's maker: us.
        let _ = self
            .connection
            .send_event(false, window, EventMask::NO_EVENT, message);
        let _ = self.connection.flush();
    }

    fn is_wake(&self, message: &ClientMessageEvent) -> bool {
        let window = self.window.get();
        message.format == 32
            && message.window == window
            && message.type_ == u32::from(AtomEnum::INTEGER)
            && message.data.as_data32()[0] == window
    }

    /// The window is gone from the server, or the server from us.
    fn gone(&self, inner: &Inner) {
        self.window.set(0);
        self.stop_reading();
        self.backlog.borrow_mut().clear();
        inner.on_destroyed();
    }

    fn event(&self, inner: &Inner, event: XEvent) {
        let window = self.window.get();
        // A window with a file dialog open is disabled, as on Win32: the
        // pointer and the keys go to the dialog, and what still comes is
        // not for the handler.
        if self.modal.get() > 0
            && matches!(
                event,
                XEvent::MotionNotify(_)
                    | XEvent::ButtonPress(_)
                    | XEvent::ButtonRelease(_)
                    | XEvent::KeyPress(_)
                    | XEvent::KeyRelease(_)
            )
        {
            return;
        }
        match event {
            XEvent::Expose(expose) if expose.window == window => {
                let mut exposed = self.exposed.get();
                exposed.add(IRect::new(
                    i32::from(expose.x),
                    i32::from(expose.y),
                    u32::from(expose.width),
                    u32::from(expose.height),
                ));
                if expose.count > 0 {
                    self.exposed.set(exposed);
                    return;
                }
                self.exposed.set(Damage::new());
                // As on Win32: the handler draws what waits, then what was
                // lost is copied from the back buffer.
                self.paint_wanted.set(false);
                inner.paint_request();
                if let Ok(back) = inner.back().try_borrow() {
                    for rect in exposed.rects() {
                        self.blit(&back, *rect);
                    }
                }
            }
            XEvent::ConfigureNotify(configure) if configure.window == window => {
                // The size now, not the notice's, which a later request of
                // ours may have overtaken.
                if let Some(size) = self.query_geometry() {
                    inner.on_size(size);
                }
            }
            XEvent::DestroyNotify(destroy) if destroy.window == window => self.gone(inner),
            XEvent::DestroyNotify(destroy) => {
                if let Some(top) = &self.top {
                    self.drag_source_gone(inner, top, destroy.window);
                }
            }
            // A host's own messages to a child window are not for it.
            XEvent::ClientMessage(message) if message.window == window => {
                self.client_message(inner, &message);
            }
            XEvent::SelectionNotify(notify) if notify.requestor == window => {
                if let Some(top) = &self.top {
                    self.drag_answered(inner, top, &notify);
                }
            }
            XEvent::PropertyNotify(property) if property.window == window => {
                if let Some(top) = &self.top {
                    self.drag_piece(inner, top, &property);
                }
            }
            XEvent::UnmapNotify(unmap) if unmap.window == window => {
                inner.input(RawInput::CaptureLost);
            }
            XEvent::MotionNotify(motion) if motion.event == window => {
                // A drag whose every button is up lost its release to
                // someone else.
                if u16::from(motion.state) & BUTTONS_HELD == 0 && inner.holds_pointer() {
                    inner.input(RawInput::CaptureLost);
                }
                inner.input(RawInput::PointerMove {
                    at: point(motion.event_x, motion.event_y),
                    modifiers: self.modifiers(u16::from(motion.state)),
                });
            }
            XEvent::LeaveNotify(leave) if leave.event == window => {
                if leave.detail == NotifyDetail::INFERIOR {
                    return;
                }
                // Without the keyboard, keys came here for the pointer's
                // sake: their releases go where it goes.
                if !inner.has_keyboard() {
                    self.release_held(inner);
                }
                if leave.mode == NotifyMode::UNGRAB && inner.holds_pointer() {
                    inner.input(RawInput::CaptureLost);
                } else {
                    self.check_grab(inner);
                }
                inner.input(RawInput::PointerLeft);
            }
            XEvent::ButtonPress(press) if press.event == window => self.press(inner, press),
            XEvent::ButtonRelease(release) if release.event == window => {
                if self.came_back(&release) {
                    return;
                }
                if let Some(button) = button(release.detail) {
                    inner.input(RawInput::PointerUp {
                        at: point(release.event_x, release.event_y),
                        button,
                        modifiers: self.modifiers(u16::from(release.state)),
                    });
                }
            }
            XEvent::KeyPress(press) if press.event == window => {
                if self.came_back(&press) {
                    return;
                }
                self.key(inner, press, true);
            }
            XEvent::KeyRelease(release) if release.event == window => {
                if self.came_back(&release) {
                    return;
                }
                self.key(inner, release, false);
            }
            // The keyboard comes back with the end of a grab, not with its
            // start on this window, whose keys the grabbing client gets.
            XEvent::FocusIn(focus) if focus.event == window => {
                if focus.mode != NotifyMode::GRAB && of_this_window(focus.detail) {
                    inner.input(RawInput::Focus(true));
                }
            }
            XEvent::FocusOut(focus) if focus.event == window => {
                // Whatever the notice says of the focus, releases may go
                // elsewhere from now: to another window, or to a client
                // that grabs the keyboard.
                self.release_held(inner);
                if focus.mode != NotifyMode::UNGRAB && of_this_window(focus.detail) {
                    self.check_grab(inner);
                    inner.input(RawInput::Focus(false));
                }
            }
            XEvent::MappingNotify(_)
            | XEvent::XkbMapNotify(_)
            | XEvent::XkbNewKeyboardNotify(_) => {
                if let Ok(keyboard) = keyboard_map(&self.connection) {
                    *self.keyboard.borrow_mut() = keyboard;
                }
            }
            XEvent::PropertyNotify(property)
                if property.window == self.resources_root
                    && property.atom == u32::from(AtomEnum::RESOURCE_MANAGER) =>
            {
                let scale = resource_scale(&self.connection, self.resources_root);
                if self.top.is_some() {
                    self.rescale(inner, scale);
                } else {
                    inner.on_system_scale(scale);
                }
            }
            // Errors too: a request on a window the host destroyed fails,
            // and the notice of that follows.
            _ => {}
        }
    }

    /// Cancels a drag if the window is out of sight. The server then takes
    /// back the pointer it held, and when a parent was unmapped says so only
    /// by taking the pointer or the keyboard away in the ordinary way.
    fn check_grab(&self, inner: &Inner) {
        if !inner.holds_pointer() {
            return;
        }
        let viewable = self.id().is_some_and(|window| {
            self.connection
                .get_window_attributes(window)
                .ok()
                .and_then(|cookie| cookie.reply().ok())
                .is_some_and(|attributes| attributes.map_state == MapState::VIEWABLE)
        });
        if !viewable {
            inner.input(RawInput::CaptureLost);
        }
    }

    /// Where the window is in its parent and how large, as the server says
    /// now.
    fn query_geometry(&self) -> Option<PhysicalSize> {
        let geometry = self
            .connection
            .get_geometry(self.id()?)
            .ok()?
            .reply()
            .ok()?;
        self.offset.set((geometry.x, geometry.y));
        Some(PhysicalSize::new(
            u32::from(geometry.width),
            u32::from(geometry.height),
        ))
    }

    fn modifiers(&self, state: u16) -> crate::Modifiers {
        self.keyboard.borrow().modifiers(state)
    }

    fn press(&self, inner: &Inner, press: ButtonPressEvent) {
        if self.came_back(&press) {
            return;
        }
        let at = point(press.event_x, press.event_y);
        let modifiers = self.modifiers(u16::from(press.state));
        if let Some(button) = button(press.detail) {
            inner.input(RawInput::PointerDown {
                at,
                button,
                modifiers,
                time_ms: press.time,
            });
            return;
        }
        let (delta_x, delta_y) = match press.detail {
            4 => (0, WHEEL_DELTA),
            5 => (0, -WHEEL_DELTA),
            6 => (-WHEEL_DELTA, 0),
            7 => (WHEEL_DELTA, 0),
            _ => return,
        };
        // A button event has the fields of a key event, in the same places.
        let origin = self.passable(
            KeyPressEvent {
                response_type: press.response_type,
                detail: press.detail,
                sequence: press.sequence,
                time: press.time,
                root: press.root,
                event: press.event,
                child: press.child,
                root_x: press.root_x,
                root_y: press.root_y,
                event_x: press.event_x,
                event_y: press.event_y,
                state: press.state,
                same_screen: press.same_screen,
            },
            1,
        );
        inner.input_from(
            RawInput::Wheel {
                at,
                delta_x,
                delta_y,
                modifiers,
            },
            Some(origin),
        );
    }

    /// Notes the key `code` as down, reported as `key`; returns whether it
    /// was down already.
    fn hold(&self, code: u8, key: crate::Key) -> bool {
        let mut held = self.held.borrow_mut();
        match held.iter_mut().find(|(down, _)| *down == code) {
            Some(kept) => {
                kept.1 = key;
                true
            }
            None => {
                held.push((code, key));
                false
            }
        }
    }

    /// Reports every held key released, for releases that may not come.
    fn release_held(&self, inner: &Inner) {
        // Taken first: the handler is called with nothing borrowed.
        let held = std::mem::take(&mut *self.held.borrow_mut());
        for (_, key) in held {
            let key = crate::KeyEvent {
                key,
                modifiers: crate::Modifiers::NONE,
                pressed: false,
            };
            inner.input(RawInput::Key { key, repeat: false });
        }
    }

    fn key(&self, inner: &Inner, event: KeyPressEvent, pressed: bool) {
        let meaning = self
            .keyboard
            .borrow()
            .meaning(event.detail, u16::from(event.state), pressed);
        // A key a host forwards by hand may have no release: it is not
        // held.
        let repeat = if pressed {
            event.response_type & SENT == 0 && self.hold(event.detail, meaning.key)
        } else {
            self.held
                .borrow_mut()
                .retain(|(down, _)| *down != event.detail);
            false
        };
        let origin = self.passable(event, 1 + u8::from(meaning.text.is_some()));
        let key = crate::KeyEvent {
            key: meaning.key,
            modifiers: meaning.modifiers,
            pressed,
        };
        inner.input_from(RawInput::Key { key, repeat }, Some(origin));
        if let Some(c) = meaning.text {
            for unit in c.encode_utf16(&mut [0; 2]) {
                inner.input_from(RawInput::Utf16(*unit), Some(origin));
            }
        }
    }

    /// Keeps `event` until the handler has answered `answers` times.
    fn passable(&self, event: KeyPressEvent, answers: u8) -> Origin {
        let id = self.next_passable.get();
        self.next_passable.set(id.wrapping_add(1));
        let mut passable = self.passable.borrow_mut();
        if passable.len() >= REMEMBERED {
            // Its answer never came: the handler's queue was full.
            passable.pop_front();
        }
        passable.push_back(Passable {
            id,
            event,
            waiting: answers,
            used: false,
        });
        Origin {
            message: u32::from(event.response_type & !SENT),
            wparam: id,
            lparam: 0,
        }
    }

    /// The handler answered an event that came from `origin`.
    pub(crate) fn answered(&self, origin: Origin, handled: Handled) {
        let finished = {
            let mut passable = self.passable.borrow_mut();
            let Some(index) = passable.iter().position(|kept| kept.id == origin.wparam) else {
                return;
            };
            let kept = &mut passable[index];
            kept.used |= handled == Handled::Yes;
            kept.waiting = kept.waiting.saturating_sub(1);
            if kept.waiting > 0 {
                return;
            }
            passable.remove(index)
        };
        if let Some(finished) = finished.filter(|finished| !finished.used) {
            self.pass_on(finished.event);
        }
    }

    /// Sends a key or wheel notch the handler did not use to the parent, as
    /// the server would have had we not asked for it: to the first window
    /// from the parent up whose owner wants such events.
    fn pass_on(&self, mut event: KeyPressEvent) {
        // An application window has no host above it to want the event.
        if self.top.is_some() {
            return;
        }
        let Some(window) = self.id() else { return };
        let kind = event.response_type & !SENT;
        let (x, y) = self.offset.get();
        event.event = self.parent;
        event.child = window;
        event.event_x = event.event_x.saturating_add(x);
        event.event_y = event.event_y.saturating_add(y);
        // A notch is a press and a release; its release came to us too.
        let kinds: &[(u8, EventMask)] = match kind {
            x11rb::protocol::xproto::KEY_PRESS_EVENT => &[(kind, EventMask::KEY_PRESS)],
            x11rb::protocol::xproto::KEY_RELEASE_EVENT => &[(kind, EventMask::KEY_RELEASE)],
            _ => &[
                (
                    x11rb::protocol::xproto::BUTTON_PRESS_EVENT,
                    EventMask::BUTTON_PRESS,
                ),
                (
                    x11rb::protocol::xproto::BUTTON_RELEASE_EVENT,
                    EventMask::BUTTON_RELEASE,
                ),
            ],
        };
        for &(kind, mask) in kinds {
            event.response_type = kind;
            {
                let mut passed = self.passed.borrow_mut();
                if passed.len() >= REMEMBERED {
                    passed.pop_front();
                }
                passed.push_back((kind, event.detail, event.time));
            }
            let _ = self.connection.send_event(true, self.parent, mask, event);
        }
        self.settle();
    }

    /// Whether `event` is one we passed on, sent back to us: it is dropped,
    /// so that a parent that returns what it gets cannot start a loop.
    fn came_back(&self, event: &impl SentEvent) -> bool {
        let (kind, detail, time) = event.identity();
        if kind & SENT == 0 {
            return false;
        }
        let mut passed = self.passed.borrow_mut();
        let found = passed
            .iter()
            .position(|&sent| sent == (kind & !SENT, detail, time));
        found.map(|index| passed.remove(index)).is_some()
    }

    pub(crate) fn blit(&self, back: &BackBuffer, rect: IRect) {
        let Some(window) = self.id() else { return };
        let size = back.size();
        let Some(rect) = rect.intersect(&size.bounds()) else {
            return;
        };
        let row_bytes = rect.width as usize * 4;
        let most = image::rows_per_request(self.max_request, row_bytes);
        let mut done = 0;
        while done < rect.height {
            let rows = most.min(rect.height - done);
            // `done` is within the back buffer, whose sides fit an i32.
            let band = IRect::new(rect.x, rect.y + done as i32, rect.width, rows);
            let mut packed = self.rows.borrow_mut();
            image::pack_rows(back.bgra(), size.width, band, self.reversed, &mut packed);
            // The back buffer's sides are at most MAX_SIDE, 16384, so the
            // position and size fit the protocol's 16 bits.
            let _ = self.connection.put_image(
                ImageFormat::Z_PIXMAP,
                window,
                self.graphics,
                band.width as u16,
                band.height as u16,
                band.x as i16,
                band.y as i16,
                0,
                24,
                &packed,
            );
            done += rows;
        }
        self.settle();
    }

    pub(crate) fn invalidate(&self, _rect: IRect) {
        self.paint_wanted.set(true);
        self.settle();
    }

    pub(crate) fn set_size(
        &self,
        inner: &Inner,
        size: PhysicalSize,
    ) -> Result<PhysicalSize, WindowError> {
        let window = self.id().ok_or(WindowError::Closed)?;
        // First, so that a window manager that holds a window to its limits
        // lets a fixed one have its new size.
        self.write_size_hints(inner, size);
        let aux = ConfigureWindowAux::new()
            .width(side(size.width))
            .height(side(size.height));
        self.connection
            .configure_window(window, &aux)
            .map_err(|_| refused("ConfigureWindow"))?;
        let actual = self.query_geometry().ok_or_else(|| refused("GetGeometry"));
        self.settle();
        actual
    }

    pub(crate) fn set_visible(&self, visible: bool) {
        let Some(window) = self.id() else { return };
        self.mapped.set(visible);
        match &self.top {
            _ if visible => drop(self.connection.map_window(window)),
            Some(top) => self.withdraw(top, window),
            None => drop(self.connection.unmap_window(window)),
        }
        self.settle();
    }

    pub(crate) fn set_timer(&self, id: TimerId, period_ms: u32) -> Result<(), WindowError> {
        self.id().ok_or(WindowError::Closed)?;
        let me = self.me.borrow().clone();
        let tick = move || {
            if let Some(inner) = me.upgrade() {
                if let Platform::X11(platform) = &inner.platform {
                    platform.turn(&inner, || {
                        inner.input(RawInput::Timer(id));
                    });
                }
            }
        };
        let handle = self
            .driver
            .every(period_ms, tick)
            .ok_or_else(|| refused("registering a timer with the host"))?;
        // The timer it replaces is cancelled with nothing borrowed.
        let old = {
            let mut timers = self.timers.borrow_mut();
            match timers.iter_mut().find(|(kept, _)| *kept == id) {
                Some(timer) => Some(std::mem::replace(&mut timer.1, handle)),
                None => {
                    timers.push((id, handle));
                    None
                }
            }
        };
        drop(old);
        Ok(())
    }

    pub(crate) fn kill_timer(&self, id: TimerId) {
        let old = {
            let mut timers = self.timers.borrow_mut();
            let index = timers.iter().position(|(kept, _)| *kept == id);
            index.map(|index| timers.remove(index))
        };
        drop(old);
    }

    /// The text on the application's clipboard; a child window has none
    /// yet.
    pub(crate) fn read_clipboard(&self) -> Option<String> {
        self.top.as_ref().and_then(|top| top.clipboard.read())
    }

    pub(crate) fn write_clipboard(&self, text: &str) -> Result<(), WindowError> {
        match &self.top {
            Some(top) => top.clipboard.write(text),
            None => Err(WindowError::Unavailable("the clipboard")),
        }
    }

    pub(crate) fn take_focus(&self) {
        let Some(window) = self.id() else { return };
        // Refused by the server, quietly, while the window is not viewable.
        let _ = self
            .connection
            .set_input_focus(InputFocus::PARENT, window, CURRENT_TIME);
        self.settle();
    }

    /// Destroys the window and cancels what it registered with the loop. The
    /// connection closes with the shared state.
    pub(crate) fn destroy(&self) {
        self.stop_reading();
        let window = self.window.replace(0);
        if window != NONE {
            let _ = self.connection.destroy_window(window);
            let _ = self.connection.flush();
        }
    }

    /// Destroys the window now and tells the shared state.
    pub(crate) fn close(&self, inner: &Inner) {
        self.destroy();
        inner.on_destroyed();
    }
}

/// What tells one key or button event from another.
trait SentEvent {
    /// Its type with the [`SENT`] bit, key or button, and time.
    fn identity(&self) -> (u8, u8, u32);
}

impl SentEvent for KeyPressEvent {
    fn identity(&self) -> (u8, u8, u32) {
        (self.response_type, self.detail, self.time)
    }
}

impl SentEvent for ButtonPressEvent {
    fn identity(&self) -> (u8, u8, u32) {
        (self.response_type, self.detail, self.time)
    }
}

fn point(x: i16, y: i16) -> PhysicalPoint {
    PhysicalPoint::new(i32::from(x), i32::from(y))
}

/// The pointer button `detail` names; the wheel's and any beyond have none.
fn button(detail: u8) -> Option<Button> {
    match detail {
        1 => Some(Button::Primary),
        2 => Some(Button::Middle),
        3 => Some(Button::Secondary),
        _ => None,
    }
}

/// Whether a focus notice is about the window's own keyboard focus, not
/// about the window under the pointer.
fn of_this_window(detail: NotifyDetail) -> bool {
    detail != NotifyDetail::POINTER
        && detail != NotifyDetail::POINTER_ROOT
        && detail != NotifyDetail::NONE
}
