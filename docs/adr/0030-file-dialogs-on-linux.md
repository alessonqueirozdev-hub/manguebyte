# ADR 0030: File dialogs on Linux

- Status: accepted
- Date: 2026-12-01
- Builds on: [ADR 0007](0007-user-interface-layer.md),
  [ADR 0010](0010-application-windows.md),
  [ADR 0028](0028-macos-and-x11-windows.md) (part 6)

## Context

On Windows the open, folder and save dialogs of `manguebyte-window` are the
system's own ([ADR 0010](0010-application-windows.md)). On Linux they answer
`WindowError::Unavailable`, so a program such as Caecilia cannot open an
organ file there. ADR 0028 left this part open because Linux has no one
dialog: the desktop environments each have their own toolkit, and a program
that links a toolkit (GTK, Qt) drags that toolkit's threads, statics and
class names into its host, which ADR 0007 forbids. What every desktop
shares is the **XDG desktop portal**
(`org.freedesktop.portal.FileChooser`, a D-Bus service on the person's
session bus): a program asks for a dialog by name, the desktop's own backend
(GTK, GNOME, KDE, Xfce through GTK) shows it, and the answer comes back as a
signal. It is also the only way a sandboxed program (Flatpak, Snap) reaches
the person's files, and it takes the parent window as an X11 window id.

The decision is therefore not which dialog, but **how to speak to the
portal**, and what to do where there is none. The hygiene of ADR 0007 holds:
no threads, no mutable statics, no hooks, no process-wide settings, nothing
that two binaries in one process would share; the dialog is modal through
the application's loop (`App::run`); and plugins run inside hosts whose loop
is not ours.

## Options

### (a) The `zbus` crate

`zbus` is MIT, the maintained D-Bus library of Rust, with `zvariant` for the
types. Measured from the crates.io index on 2026-12-01 (not by building,
nothing was downloaded to the project):

- Its dependency tree for 5.x is about **66 crates, about 40 of them not yet
  in `Cargo.lock`** (`async-io`, `async-executor`, `async-lock`,
  `async-process`, `blocking`, `polling`, `event-listener`, `tracing`,
  `uuid`, `zvariant` and its derives, `enumflags2`, `winnow`, `toml_edit`
  through `proc-macro-crate`, a second major of `syn`, and more). 6.x, the
  current major, was not measured.
- Its latest 5.x needs Rust 1.87 (5.13.2 is the last to declare 1.85), and
  `uuid` 1.89: the workspace's `rust-version` is 1.85.
- It is asynchronous. Without a runtime of ours it runs a helper thread for
  each connection, and `async-io`'s documentation says the first use of
  `Async` or `Timer` spawns a thread named "async-io" for the whole process,
  with a global reactor. That is a thread and global state in a plugin's
  host, which ADR 0007 rules out; with `tokio` we would instead bring a
  runtime to drive from our own loop. Its blocking API hides the same.
- A modal loop through `App::run` needs the connection's descriptor in the
  loop's `poll`. zbus gives no descriptor of its own to wait on while it owns
  the socket on another thread.
- Upside: complete, tested by many, and `ashpd` (MIT) wraps the portals on
  top of it.

### (b) A minimal D-Bus client of our own

A client over the session bus's Unix socket that does only what this needs:
`EXTERNAL` authentication, `Hello`, `AddMatch`, method calls with a body of
a dozen types, and the `Response` signal. A little over 1,500 lines of safe
Rust besides its tests, written from the D-Bus specification and the
portal's documentation, which are both short.

- **No new crate.** It uses `std`'s `UnixStream` and `rustix`, which
  `manguebyte-window` already depends on (one more of its features,
  `process`, for the user id the `EXTERNAL` mechanism sends).
- No thread, no static: the connection is made for a dialog and closed when
  it ends, and its descriptor is waited on by the loop that already waits on
  the X connections and the timers.
- It is ours to get wrong: the wire format (alignment, padding, byte order,
  signatures), the authentication and the limits. Mitigation: unit tests
  against byte vectors taken from the specification (the marshalling
  examples, in both byte orders), a decoder that never panics on any prefix
  of a valid message, and an integration test against a private
  `dbus-daemon`, which refuses malformed messages itself, so the real bus
  is the judge of what we send.
- It does not claim to be a D-Bus library. It speaks what the portal's
  FileChooser needs and refuses the rest (file descriptor passing, other
  transports, big messages).

### (c) `zenity` or `kdialog` as a program

Run the program and read its output.

- No D-Bus at all, but it needs the program installed (this machine has
  `zenity`, not `kdialog`), a different one per desktop, with different
  switches and different answers.
- A path is read from text with a separator: a file name with the separator
  or a newline in it is read wrongly.
- A child process in a plugin's host (whose `SIGCHLD` handling is not ours),
  waited for with a pipe and `poll`, which is possible without threads but
  fragile.
- No sandbox integration, and `zenity` 4 has no switch to make its window
  modal to a foreign window.

Not rejected as a last resort, but not proposed here: it is a second code
path to test and maintain for desktops that, by now, all have the portal.

### (d) A dialog drawn by `manguebyte-ui`

The interface layer could draw a file browser itself, as it does the popup
menus (ADR 0007), which works everywhere and needs no service.

- `manguebyte-window` cannot call it: `window` sits below `ui` and `gui`
  (ADR 0001), so the fallback would live in `manguebyte-gui` and replace the
  system's dialog only there.
- It is a large piece of work (listing a folder without stalling the loop,
  places, hidden files, thumbnails of nothing, keyboard use, text input in a
  path field, accessibility) and it is not the person's own dialog, with
  their bookmarks and recent files, nor does it reach files a sandbox hides.

Recorded as the last fallback, to be done when a platform has no portal at
all ([TECH_DEBT](../TECH_DEBT.md) item 128).

## Decision

**Option (b), with a clear error where there is no portal.** No dependency
is added.

1. **The client.** `manguebyte-window` (Linux only) has a small D-Bus
   client in its X11 backend. A dialog opens its own connection to the
   session bus (`DBUS_SESSION_BUS_ADDRESS`, else `$XDG_RUNTIME_DIR/bus`),
   authenticates with `EXTERNAL`, says `Hello`, asks the portal for the
   version of `org.freedesktop.portal.FileChooser` (which also starts the
   portal if the bus can), and calls `OpenFile` or `SaveFile`. It reads
   nothing of the bus until it is asked to, never blocks on the answer,
   and closes the connection when the dialog ends. Several dialogs at once
   (one inside another, as the loop lets a handler open) are several
   connections, with nothing shared.
2. **The three dialogs.** Open one or several files, pick a folder (needs
   version 3 of the interface) and save; filters, the starting folder, the
   name to save as and the title; the parent as `x11:<xid>` in hexadecimal,
   and `modal`. A filter's patterns are written case-insensitively
   (`*.[wW][aA][vV]`), since the portal's globs are case-sensitive and
   Windows' are not. A save name typed with no extension gets the first
   filter's first, unless that file exists, since the system has not asked
   about overwriting it. A `Response` of 1 (cancelled) or any code but 0 is
   "nothing chosen": the GTK backend answers Escape with 2 ("ended some other
   way"), found by hand on Xfce, and reporting that as a failure would
   scold the person for dismissing a dialog.
3. **Modal through the application's loop.** While a dialog is open, the
   window that asked runs the loop of its application inside the call:
   the other windows, the clipboard and the application's timers go on, the
   owner window's handler hears of what happens queued, as always, but the
   window takes no pointer, key, close request or drag, as a disabled window
   on Win32 takes none. The loop also waits on the connection's descriptor. If the owner window is closed
   or the application asked to quit, the dialog is closed (the portal's
   `Request.Close`) and the call returns "nothing chosen". The call does not
   wait for the portal to name the request if it has not yet (a portal
   being started may take seconds): the request, with its own connection,
   goes to the application, whose loop sends the `Close` when the portal
   names it, or drops it when the portal answers or its 25 seconds are up.
   `App::run` waits at most 5 seconds for such requests before it returns;
   after that the portal is left to see its caller leave the bus.
4. **Plugins in hosts.** A child window inside a host's window has no loop
   of its own to run and the host's is not ours to run: waiting for the
   dialog in the call would stop the host's interface (and every other
   plugin's) for as long as the person takes. A child window's dialogs
   therefore answer `WindowError::Unavailable`, as before. An asynchronous
   form (the answer arriving as an event) is [TECH_DEBT](../TECH_DEBT.md)
   item 128.
5. **No portal, said clearly.** A new `WindowError::DialogService(String)`
   says what failed in words for a person: no session bus, no
   `org.freedesktop.portal.Desktop` on it, no file chooser behind it (no
   backend installed), an interface too old for folders, or what the portal
   or the bus answered. Nothing falls back silently.
6. **What the answer is trusted for.** The `Response` signal is taken only
   from the connection that owns `org.freedesktop.portal.Desktop` (known
   from its first reply) and for the request's own path; the dialog ends if
   that name leaves the bus or the bus closes. A malformed message ends the
   dialog with an error. Messages and arrays are limited (16 MiB), and
   nothing in the decoder panics or allocates from an unchecked length.

## Proof, and what cannot be proved

- Unit tests encode and decode against byte vectors written from the
  D-Bus specification (the three-strings, the `INT64` array and the variant
  examples, big- and little-endian, and a header), the address and `%`
  rules, and the portal's option dictionaries.
- A scripted fake bus and portal over a `socketpair` test the whole client
  in every case the real services rarely produce: the signal before the
  reply, a signal from another sender, the portal leaving, a closed
  connection, a big-endian peer, each failure's wording.
- A private `dbus-daemon` (started with a configuration that lists no
  service directory, so that the portal of the person's own desktop can
  never be woken) carries a fake `org.freedesktop.portal.Desktop` for an
  tests under `Xvfb` that open an application window and show dialogs
  through the real loop: the application's timers tick while one is open,
  the parent is the window, cancelling gives nothing, no portal gives the
  error, closing the window or asking to quit closes the dialog (also when
  the portal names the request 1.5 seconds after the call), and a
  press sent to the window while a dialog is open is dropped (a press after
  it is not). They need `dbus-daemon`: the `Window probe (X11)` job sets
  `MANGUEBYTE_REQUIRE_DBUS` and fails if it is missing; elsewhere those
  tests say they were skipped.
- **Not proved in CI:** the dialog a real desktop draws. No test clicks a
  real portal backend. It was done by hand, once, on the development
  machine (Xfce with `xdg-desktop-portal-gtk`), with
  `examples/dialogs.rs`: the three dialogs opened modal and transient for
  the window, cancelling and Escape gave nothing, a typed path came back,
  and a saved name got its extension. Later, with a private
  `xdg-desktop-portal-gtk` under `Xvfb`, a filter of `wav` and `flac`
  listed `kick.wav`, `SNARE.WAV`, `Hat.Wav` and `loop.flac` and hid
  `notes.txt`: the GTK backend reads the bracketed patterns as the portal's
  documentation suggests. That says nothing for GNOME, KDE,
  Flatpak or Snap. Caecilia's console has no file picker wired yet (only
  its Windows installer uses the dialogs), so it was not the program used.

## Consequences

- No dependency, and the crate stays free of threads and statics.
- About 1,300 more lines of ours to keep correct, in one module, against a
  stable protocol.
- A desktop with no portal has no file dialogs yet. The error says so, and
  programs may offer another way to name a file.
- A plugin editor on Linux cannot open a system dialog until the
  asynchronous form exists.
- The numbers in option (a) are estimates from index metadata, to be
  re-measured if the choice is reopened.
