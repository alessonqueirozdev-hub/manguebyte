//! An application's top-level windows: how they are made, what they tell
//! the window manager (ICCCM and EWMH), the close request, and a change of
//! scale.

use std::cell::RefCell;
use std::rc::Rc;

use manguebyte_gfx::Pixmap;
use x11rb::connection::Connection as _;
use x11rb::properties::{WmHints, WmHintsState, WmSizeHints, WmSizeHintsSpecification};
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageEvent, ConnectionExt as _, EventMask, Gravity, PropMode,
    UNMAP_NOTIFY_EVENT, UnmapNotifyEvent,
};
use x11rb::wrapper::ConnectionExt as _;

use super::clipboard::Clipboard;
use super::connect::{self, Connection};
use super::selection::to_latin1;
use super::{Driver, Made, Place, X11Platform, make, refused, side, window_events, xdnd};
use crate::app::{AppInner, AppWindowOptions, Frame, device_size};
use crate::dispatch::WindowHandler;
use crate::event::{PhysicalPoint, PhysicalSize};
use crate::window::{Inner, Platform, WindowError, WindowOptions};

/// What an application window has that a child window does not.
pub(super) struct TopLevel {
    /// The application's clipboard, and the atoms.
    pub(super) clipboard: Rc<Clipboard>,
    /// The root of the window's screen.
    pub(super) root: u32,
    /// The drag over the window, if any.
    pub(super) drag: RefCell<Option<xdnd::Drag>>,
}

/// The size limits a window manager is told of, for a window of `size` at
/// `scale`: those the window was asked to have, or its size alone when the
/// person may not resize it.
fn size_hints(
    frame: &Frame,
    scale: f64,
    size: PhysicalSize,
    position: Option<PhysicalPoint>,
) -> WmSizeHints {
    let pair = |size: PhysicalSize| (side(size.width) as i32, side(size.height) as i32);
    let (min, max) = frame.limits(scale);
    let (min, max) = if frame.resizable {
        (frame.min.map(|_| pair(min)), frame.max.map(|_| pair(max)))
    } else {
        (Some(pair(size)), Some(pair(size)))
    };
    WmSizeHints {
        position: position.map(|at| (WmSizeHintsSpecification::UserSpecified, at.x, at.y)),
        min_size: min,
        max_size: max,
        // The position is that of the frame the window manager adds.
        win_gravity: Some(Gravity::NORTH_WEST),
        ..WmSizeHints::new()
    }
}

/// The value of `WM_CLASS` for a program named `name`: the name, and the
/// name with a capital, each ended by a NUL. The property is of type
/// `STRING`, which is Latin-1: a character beyond it is a question mark.
fn class_of(name: &str) -> Vec<u8> {
    let name = name.split('\0').next().unwrap_or_default();
    let mut class = name.to_owned();
    if let Some(first) = class.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    let mut value = to_latin1(name);
    value.push(0);
    value.extend(to_latin1(&class));
    value.push(0);
    value
}

/// The running program's name, which tells its windows from others'.
fn program_name() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|path| Some(path.file_name()?.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "manguebyte".to_owned())
}

/// Sets the title, in UTF-8 for window managers of today (`_NET_WM_NAME`)
/// and in `WM_NAME` for older ones.
fn write_title(
    connection: &Connection,
    clipboard: &Clipboard,
    window: u32,
    title: &str,
) -> Result<(), WindowError> {
    let atoms = &clipboard.atoms;
    let failed = |_| refused("ChangeProperty");
    connection
        .change_property8(
            PropMode::REPLACE,
            window,
            atoms._NET_WM_NAME,
            atoms.UTF8_STRING,
            title.as_bytes(),
        )
        .map_err(failed)?;
    // `STRING` is Latin-1.
    let latin1 = title.chars().all(|c| u32::from(c) <= 0xFF);
    let (type_, bytes) = if latin1 {
        (AtomEnum::STRING.into(), to_latin1(title))
    } else {
        (atoms.UTF8_STRING, title.as_bytes().to_vec())
    };
    connection
        .change_property8(PropMode::REPLACE, window, AtomEnum::WM_NAME, type_, &bytes)
        .map_err(failed)?;
    Ok(())
}

/// The value of `_NET_WM_ICON` (EWMH) for the icon in `sizes`: each one's
/// width, height and pixels, a word to a pixel with alpha in the high byte,
/// then red, green and blue, none of them premultiplied.
fn icon_words(sizes: &[Pixmap]) -> Vec<u32> {
    let mut words = Vec::new();
    for size in sizes {
        words.extend_from_slice(&[size.width(), size.height()]);
        words.extend(size.data().chunks_exact(4).map(|pixel| {
            let alpha = u32::from(pixel[3]);
            // Rounded to the nearest; nothing of a clear pixel is left.
            let straight = |c: u8| {
                (u32::from(c) * 255 + alpha / 2)
                    .checked_div(alpha)
                    .map_or(0, |c| c.min(255))
            };
            (alpha << 24)
                | (straight(pixel[0]) << 16)
                | (straight(pixel[1]) << 8)
                | straight(pixel[2])
        }));
    }
    words
}

/// Tells the window manager of a new window.
fn describe(
    platform: &X11Platform,
    top: &TopLevel,
    window: u32,
    title: &str,
    options: &AppWindowOptions,
) -> Result<(), WindowError> {
    let connection = &platform.connection;
    let atoms = &top.clipboard.atoms;
    let failed = |_| refused("ChangeProperty");
    write_title(connection, &top.clipboard, window, title)?;
    connection
        .change_property8(
            PropMode::REPLACE,
            window,
            AtomEnum::WM_CLASS,
            AtomEnum::STRING,
            &class_of(&program_name()),
        )
        .map_err(failed)?;
    connection
        .change_property32(
            PropMode::REPLACE,
            window,
            atoms.WM_PROTOCOLS,
            AtomEnum::ATOM,
            &[atoms.WM_DELETE_WINDOW],
        )
        .map_err(failed)?;
    WmHints {
        input: Some(true),
        initial_state: Some(WmHintsState::Normal),
        ..WmHints::new()
    }
    .set(connection, window)
    .map_err(failed)?;
    connection
        .change_property32(
            PropMode::REPLACE,
            window,
            atoms._NET_WM_WINDOW_TYPE,
            AtomEnum::ATOM,
            &[atoms._NET_WM_WINDOW_TYPE_NORMAL],
        )
        .map_err(failed)?;
    if !options.activate {
        // No time of the person's asked for the window: it is not to take
        // the keyboard when shown.
        connection
            .change_property32(
                PropMode::REPLACE,
                window,
                atoms._NET_WM_USER_TIME,
                AtomEnum::CARDINAL,
                &[0],
            )
            .map_err(failed)?;
    }
    if options.accepts_drops {
        connection
            .change_property32(
                PropMode::REPLACE,
                window,
                atoms.XdndAware,
                AtomEnum::ATOM,
                &[xdnd::VERSION],
            )
            .map_err(failed)?;
    }
    Ok(())
}

/// Makes a top-level window of the application `app`.
pub(crate) fn open_top_level(
    options: &AppWindowOptions,
    frame: Frame,
    app: Rc<AppInner>,
    handler: Box<dyn WindowHandler>,
) -> Result<Rc<Inner>, WindowError> {
    let x11 = app
        .x11()
        .ok_or_else(|| refused("finding the application"))?;
    let (clipboard, timers) = (Rc::clone(&x11.clipboard), Rc::downgrade(&x11.timers));
    let (connection, screen) = connect::connect()?;
    let root = connection
        .setup()
        .roots
        .get(screen)
        .map(|screen| screen.root)
        .ok_or_else(|| refused("finding the screen"))?;
    // Property changes too, for data dropped a piece at a time.
    let events = window_events() | EventMask::PROPERTY_CHANGE;
    // Failing here closes the connection, which destroys what was made.
    let made = make(
        &connection,
        Place {
            root,
            parent: root,
            events,
            at: options.position,
        },
        |scale| frame.clamp(device_size(options.size, scale), scale),
    )?;
    let Made {
        window,
        size,
        scale,
        ..
    } = made;
    let hints = size_hints(&frame, scale, size, options.position);
    let title = frame.title.borrow().clone();
    let window_options = WindowOptions {
        size,
        scale: None,
        visible: options.visible,
        focus_on_click: true,
        accepts_drops: options.accepts_drops,
    };
    let top = TopLevel {
        clipboard,
        root,
        drag: RefCell::new(None),
    };
    let platform = X11Platform::new(connection, made, root, Driver::App(timers), Some(top));
    let inner = Rc::new(Inner::with_frame(
        Platform::X11(platform),
        &window_options,
        handler,
        Some(frame),
        Some(app),
    ));
    let Platform::X11(platform) = &inner.platform else {
        unreachable!("made just above");
    };
    *platform.me.borrow_mut() = Rc::downgrade(&inner);
    // The starting size and scale: no event for them.
    inner.quiet.set(true);
    inner.init_system_scale(scale);
    inner.on_size(size);
    inner.quiet.set(false);

    let described = platform
        .top
        .as_ref()
        .ok_or_else(|| refused("describing the window"))
        .and_then(|top| describe(platform, top, window, &title, options))
        .and_then(|()| {
            hints
                .set_normal_hints(&platform.connection, window)
                .map(drop)
                .map_err(|_| refused("ChangeProperty"))
        });
    if let Err(error) = described {
        // Nobody had the window yet: its handler hears nothing of its end.
        if let Some(handler) = inner.dispatcher().retire() {
            crate::dispatch::drop_quietly(handler);
        }
        platform.destroy();
        return Err(error);
    }
    inner.drops.set(options.accepts_drops);
    if options.visible {
        platform.set_visible(true);
    }
    platform.settle();
    Ok(inner)
}

impl X11Platform {
    /// A client message to an application window.
    pub(super) fn client_message(&self, inner: &Inner, message: &ClientMessageEvent) {
        let Some(top) = &self.top else { return };
        // A window with a dialog open takes neither a close request nor a
        // drag.
        if self.modal.get() > 0 {
            return;
        }
        let atoms = &top.clipboard.atoms;
        if message.type_ == atoms.WM_PROTOCOLS {
            // The window stays until the handler closes it.
            if message.format == 32 && message.data.as_data32()[0] == atoms.WM_DELETE_WINDOW {
                inner.close_requested();
            }
        } else {
            self.drag_message(inner, top, message);
        }
    }

    pub(crate) fn set_title(&self, title: &str) -> Result<(), WindowError> {
        // Only an application window has a title.
        let top = self.top.as_ref().ok_or(WindowError::NotAppWindow)?;
        let window = self.id().ok_or(WindowError::Closed)?;
        write_title(&self.connection, &top.clipboard, window, title)?;
        self.settle();
        Ok(())
    }

    pub(crate) fn set_icon(&self, sizes: &[Pixmap]) -> Result<(), WindowError> {
        let top = self.top.as_ref().ok_or(WindowError::NotAppWindow)?;
        let window = self.id().ok_or(WindowError::Closed)?;
        let property = top.clipboard.atoms._NET_WM_ICON;
        let written = if sizes.is_empty() {
            self.connection.delete_property(window, property)
        } else {
            self.connection.change_property32(
                PropMode::REPLACE,
                window,
                property,
                AtomEnum::CARDINAL,
                &icon_words(sizes),
            )
        };
        // Refused here when it is more than the server takes in a request.
        written.map_err(|_| refused("ChangeProperty"))?;
        self.settle();
        Ok(())
    }

    /// Tells the window manager the limits of a window about to be `size`.
    pub(crate) fn write_size_hints(&self, inner: &Inner, size: PhysicalSize) {
        let (Some(_), Some(frame), Some(window)) = (&self.top, &inner.frame, self.id()) else {
            return;
        };
        let hints = size_hints(frame, inner.scale(), size, None);
        let _ = hints.set_normal_hints(&self.connection, window);
    }

    /// The resources ask for `scale` now: an application window keeps its
    /// logical size, within its limits, as a window moved to another
    /// monitor does on Win32. The scale changes first, then the size.
    pub(super) fn rescale(&self, inner: &Inner, scale: f64) {
        let before = inner.scale();
        let size = inner.size();
        let by = scale / before;
        // `as` saturates, and the limits come after.
        let scaled = |pixels: u32| side((f64::from(pixels) * by).round() as u32);
        let suggested = PhysicalSize::new(scaled(size.width), scaled(size.height));
        let wanted = inner.on_dpi_changed(scale, suggested);
        // A scale the host set holds, whatever the resources say.
        if inner.scale() != before && inner.is_open() {
            if let Ok(actual) = self.set_size(inner, wanted) {
                inner.on_size(actual);
            }
        }
    }

    /// Takes an application window off the screen as ICCCM asks, so that
    /// its window manager forgets it until it is shown again.
    pub(super) fn withdraw(&self, top: &TopLevel, window: u32) {
        let _ = self.connection.unmap_window(window);
        let notice = UnmapNotifyEvent {
            response_type: UNMAP_NOTIFY_EVENT,
            sequence: 0,
            event: top.root,
            window,
            from_configure: false,
        };
        let _ = self.connection.send_event(
            false,
            top.root,
            EventMask::SUBSTRUCTURE_NOTIFY | EventMask::SUBSTRUCTURE_REDIRECT,
            notice,
        );
    }
}

#[cfg(test)]
mod tests {
    use manguebyte_gfx::Size;

    use super::*;

    #[test]
    fn the_hints_are_the_limits_in_device_pixels() {
        let options = AppWindowOptions::new("t", Size::new(100.0, 80.0))
            .with_min_size(Size::new(50.0, 40.0))
            .with_max_size(Size::new(200.0, 120.0));
        let frame = Frame::new(&options);
        let hints = size_hints(&frame, 1.5, PhysicalSize::new(150, 120), None);
        assert_eq!(hints.min_size, Some((75, 60)));
        assert_eq!(hints.max_size, Some((300, 180)));
        assert!(hints.position.is_none());
        assert_eq!(hints.win_gravity, Some(Gravity::NORTH_WEST));
        // No limits asked for, none told.
        let free = Frame::new(&AppWindowOptions::new("t", Size::new(1.0, 1.0)));
        let hints = size_hints(&free, 1.0, PhysicalSize::new(1, 1), None);
        assert_eq!((hints.min_size, hints.max_size), (None, None));
        // A fixed window is exactly its size.
        let fixed = Frame::new(&options.fixed());
        let at = Some(PhysicalPoint::new(-3, 7));
        let hints = size_hints(&fixed, 1.5, PhysicalSize::new(90, 70), at);
        assert_eq!(hints.min_size, Some((90, 70)));
        assert_eq!(hints.max_size, Some((90, 70)));
        assert!(matches!(
            hints.position,
            Some((WmSizeHintsSpecification::UserSpecified, -3, 7))
        ));
    }

    #[test]
    fn an_icon_is_words_of_straight_argb() {
        let two = Pixmap::from_premultiplied(2, 1, vec![10, 20, 30, 255, 64, 32, 0, 128])
            .expect("premultiplied");
        let clear = Pixmap::new(1, 1).expect("small");
        assert_eq!(
            icon_words(&[two, clear]),
            [2, 1, 0xFF0A_141E, 0x8080_4000, 1, 1, 0]
        );
        assert_eq!(icon_words(&[]), [] as [u32; 0]);
    }

    #[test]
    fn the_class_is_the_programs_name() {
        assert_eq!(class_of("caecilia"), b"caecilia\0Caecilia\0");
        // Latin-1, as the property's type says, and a question mark for
        // what Latin-1 lacks.
        assert_eq!(class_of("órgão"), b"\xF3rg\xE3o\0\xF3rg\xE3o\0");
        assert_eq!(class_of("♪a"), b"?a\0?a\0");
        assert_eq!(class_of(""), b"\0\0");
        assert_eq!(class_of("a\0b"), b"a\0A\0");
    }
}
