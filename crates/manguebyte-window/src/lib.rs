//! Platform windows for the Manguebyte user interface.
//!
//! A [`Window`] is either a child of the window a host gives a plugin
//! editor (a [`ParentWindow`] from the editor contract, [`Window::open`]),
//! or an application's own top-level window ([`App::open_window`]), with
//! a title, limits to its size and a close request
//! ([`Event::CloseRequested`]) that the application answers. It belongs to
//! the thread that made it (the host's main thread in a plugin), sends
//! everything that happens to it to a [`WindowHandler`] as [`Event`]s, and
//! shows premultiplied RGBA [`Pixmap`]s through a back buffer of its own:
//! presenting converts and copies only the rectangles asked for, and an
//! expose is answered from the back buffer without the handler.
//!
//! An [`App`] runs the loop for its windows until the last one closes;
//! child windows never need it, as they run on the host's loop. Either kind
//! of window can take files and text dragged onto it
//! ([`WindowOptions::with_file_drops`], [`Event::Drop`]) and show the
//! system's dialogs for opening files, picking a folder and saving
//! ([`WindowCx::open_files`], [`FileDialog`]). ADR 0010 says why and how.
//!
//! Three backends implement it:
//!
//! - **Win32** (on Windows): a `WS_CHILD` window inside a `Win32` parent,
//!   or an overlapped top-level window, presenting with
//!   `SetDIBitsToDevice`; drops through OLE, dialogs through
//!   `IFileOpenDialog` and `IFileSaveDialog`. See the `win32` module
//!   (built on Windows only) for what it does and does not do to the
//!   process.
//! - **macOS** (on macOS, child windows only): an `NSView` inside a `Cocoa`
//!   parent, presenting as layer contents. See the `macos` module (built on
//!   macOS only) for what it does and does not do, including what is not
//!   there yet.
//! - **X11** (on Linux): a child window inside an X11 parent, for plugin
//!   editors, made with [`Window::open_with_context`] and driven by the
//!   host's loop; or an application's own top-level window, driven by
//!   [`App::run`], with the clipboard and drops through XDND. Neither has
//!   a thread of its own. It presents with `PutImage`, speaks to the server
//!   in pure Rust (neither libX11 nor libxcb), and takes its scale from
//!   `Xft.dpi`. Its application windows show the system's file dialogs
//!   through the XDG desktop portal, with a small D-Bus client of the
//!   crate's own (ADR 0030); its child windows have no clipboard, drops or
//!   dialogs. The interface glue opens editors in its child windows, so the
//!   CLAP and VST 3 wrappers do in a host that gives the editor a loop; this
//!   is tested under `Xvfb` with the framework's own host, not in a DAW
//!   (ADR 0028).
//! - **Headless** ([`Window::headless`], [`App::headless`], on every
//!   system): no system window at all. A test drives it through
//!   [`Headless`], which injects [`RawInput`], exposes, resizes, fires
//!   timers, destroys the parent, asks to close, drags files on, scripts
//!   the dialogs' answers, and reads back what the window shows, and
//!   through [`HeadlessApp`], which posts the steps the loop runs.
//!
//! All run the same code for everything but the system calls: damage
//! merging ([`Damage`]), the back buffer and its pixel conversion, the
//! conversion from device to logical pixels, pointer capture and click
//! counting, timers, the text caret, and the queue that keeps the handler
//! from being re-entered. A [`Clipboard`] is the system's on Win32 and for
//! X11 application windows, and one of the window's own when headless; an
//! X11 child window's reads nothing and refuses to write, and macOS has
//! none yet.
//!
//! # Units
//!
//! Sizes, damage and presented pixmaps are in device pixels. Pointer
//! events carry both the device position and the logical one, which is
//! the device position divided by [`scale`](Window::scale). The scale is
//! the host's when it gave one ([`WindowOptions::with_scale`],
//! [`set_host_scale`](Window::set_host_scale)), and otherwise the system's
//! for the window.
//!
//! # Reentrancy
//!
//! A handler may resize the window, take the keyboard, or do anything else
//! that makes the system send the window a message at once. Such a message
//! arrives while the handler is still running; the window queues the event
//! and delivers it right after the handler returns, in order. The handler
//! is never re-entered. While it runs, repeated timer ticks, pointer moves
//! and paints are merged, and at most [`MAX_QUEUED`] events wait; what is
//! dropped beyond that is counted ([`Window::dropped_events`]).
//!
//! ```
//! use std::cell::RefCell;
//! use std::rc::Rc;
//! use manguebyte_window::{Event, Handled, PhysicalSize, RawInput, TimerId, Window, WindowCx, WindowOptions};
//!
//! let seen = Rc::new(RefCell::new(Vec::new()));
//! let log = Rc::clone(&seen);
//! let (window, headless) = Window::headless(
//!     WindowOptions::new(PhysicalSize::new(200, 100)),
//!     move |window: &WindowCx<'_>, event| {
//!         log.borrow_mut().push(format!("{event:?}"));
//!         if event == Event::Timer(TimerId(1)) {
//!             // The system answers at once; the event waits for us.
//!             window.resize(PhysicalSize::new(300, 100)).expect("open");
//!             log.borrow_mut().push("returning".to_string());
//!         }
//!         Handled::Yes
//!     },
//! )
//! .expect("valid options");
//!
//! window.set_timer(TimerId(1), 16).expect("open");
//! headless.input(RawInput::Timer(TimerId(1)));
//! assert_eq!(
//!     *seen.borrow(),
//!     [
//!         "Timer(TimerId(1))",
//!         "returning",
//!         "Resized(PhysicalSize { width: 300, height: 100 })",
//!     ]
//! );
//! assert_eq!(window.deferred_events(), 1);
//! ```
//!
//! # Hygiene
//!
//! Nothing here keeps mutable statics, starts threads, installs hooks or
//! changes a process-wide setting, and no name it gives the system is the
//! same in two binaries (ADR 0007); the X11 backend gives the server no
//! name of its own. This crate never reaches a crate that processes
//! audio.

#![deny(unsafe_code)]

mod app;
mod clipboard;
mod cocoa;
mod convert;
mod damage;
#[cfg(target_os = "linux")]
mod dbus;
mod dialog;
mod dispatch;
mod drag;
mod event;
mod headless;
mod pixels;
mod pointer;
mod window;

#[cfg(windows)]
#[allow(unsafe_code)]
pub mod win32;
#[cfg(target_os = "linux")]
mod x11;

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
pub mod macos;

pub use app::{App, AppWindowOptions, HeadlessApp, RunEnd};
pub use clipboard::{Clipboard, MAX_CLIPBOARD_UNITS};
pub use damage::{Damage, MAX_RECTS};
pub use dialog::{DialogKind, DialogRequest, Dialogs, FileDialog, FileFilter};
pub use dispatch::{MAX_QUEUED, WindowHandler};
pub use drag::{DragData, MAX_DRAGGED_FILES};
pub use event::{
    Button, Event, Handled, Key, KeyEvent, Modifiers, PhysicalPoint, PhysicalSize, PointerEvent,
    RawInput, TimerId, WHEEL_DELTA,
};
pub use headless::Headless;
pub use manguebyte_gfx::{IRect, Pixmap};
pub use manguebyte_plugin::editor::{ParentWindow, WindowApi};
pub use window::{MAX_ICON_SIDE, Window, WindowCx, WindowError, WindowOptions};

/// Whether the person lets interfaces animate: false when they asked the
/// system for less motion. On Windows this is the "Animation effects"
/// setting (`SPI_GETCLIENTAREAANIMATION`); elsewhere, and when it cannot
/// be read, it is true. It is read when called, so a window that opens
/// after the setting changes follows it.
///
/// ```
/// // Either answer is fine: it is the machine's setting.
/// let _animate: bool = manguebyte_window::system_motion();
/// ```
pub fn system_motion() -> bool {
    #[cfg(windows)]
    {
        win32::client_area_animation()
    }
    #[cfg(not(windows))]
    {
        true
    }
}
