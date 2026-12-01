# manguebyte-window

Platform windows for the Manguebyte user interface: child windows for plugin editors, application windows and their loop, file drops and file dialogs, with Win32, X11 and headless backends. File dialogs are Win32's, the desktop portal's on Linux, and the headless backend's.

Part of the [Manguebyte Audio Framework](https://github.com/alessonqueirozdev-hub/manguebyte). Most projects depend on
[`manguebyte`](https://crates.io/crates/manguebyte), which gathers every part
under one name; depend on this crate directly to use only this part.

Documentation: <https://docs.rs/manguebyte-window>

## What is in it

- `Window`: a child of a host's window for a plugin editor
  (`Window::open`, or `Window::open_with_context` on X11), or an
  application's own top-level window (`App::open_window`) with a title,
  size limits and a close request the application answers, with the
  program's icon (resource 1) on Win32 and the one `set_icon` gives on
  X11. Both present premultiplied pixmaps
  from a back buffer, with damage, timers, input and the system's scale.
- `App::run`: the loop of an application's windows, until the last one
  closes or it is asked to quit. Plugins never need it.
- `App::set_timer`: timers of the application, which call the program
  on the application's thread (to follow devices, save state) whether or
  not a window is shown (ADR 0024).
- The clipboard, for text: on Win32, and on X11 for application windows.
- Files and text dragged onto a window (`with_file_drops`,
  `Event::Drop`), through OLE on Win32 and XDND for X11 application
  windows.
- The system's dialogs to open files, pick a folder and save
  (`open_files`, `pick_folder`, `save_file`): Win32's own, and on Linux the
  desktop's, asked of the XDG desktop portal over D-Bus with a small client
  of the crate's own (ADR 0030), for application windows.
- A headless backend for all of it on every system, which tests drive and
  script (`Headless`, `HeadlessApp`).
- `system_motion()`: whether the person lets interfaces animate (Windows'
  "Animation effects" setting), which the interface follows (ADR 0011).

Backends: Win32 (ADR 0007 and ADR 0010 say what it does and does not do
to a process), X11 on Linux, and headless. The X11 backend (ADR 0028,
parts 1 and 4) speaks to the server in pure Rust (neither libX11 nor
libxcb). Its child windows, for editors in a host's window, run on the
host's loop and have no clipboard or drops yet, and the plugin formats do
not open editors with them yet. Its application windows run on `App::run`
and have the clipboard, drops, file dialogs and an icon the program gives
them (`Window::set_icon`).
macOS is not built yet.

## Licence

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.
