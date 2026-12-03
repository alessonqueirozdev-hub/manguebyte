//! The system's file dialogs on X11, through the XDG desktop portal
//! (ADR 0030).
//!
//! A dialog is a request to `org.freedesktop.portal.FileChooser` on the
//! person's session bus: the portal's backend for their desktop shows it,
//! and the answer comes back as the `Response` signal of the request. The
//! [`Request`] speaks to the bus through the small client of
//! [`crate::dbus`], without waiting: it is asked to look at what the bus
//! has said ([`Request::poll`]) and its descriptor is one more the
//! application's loop waits on.
//!
//! The call [`X11Platform::dialog`] makes is modal in the way a Win32 dialog
//! is: it runs the loop of the application until the person answers. The
//! other windows, the clipboard and the application's timers go on; the
//! window that asked repaints from its back buffer and its handler hears of
//! what happens queued, as always, but it takes no pointer, key, close
//! request or drag.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use x11rb::CURRENT_TIME;
use x11rb::protocol::xproto::ConnectionExt as _;

use super::{EVENTS_PER_TURN, X11Platform, refused};
use crate::dbus::connection::{BusError, Connection, Endpoint};
use crate::dbus::message::{Kind, Message, NO_REPLY_EXPECTED};
use crate::dbus::wire::Value;
use crate::dialog::{DialogKind, FileDialog, FileFilter};
use crate::event::RawInput;
use crate::window::{Inner, WindowError};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const CHOOSER: &str = "org.freedesktop.portal.FileChooser";
const REQUEST: &str = "org.freedesktop.portal.Request";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const BUS: &str = "org.freedesktop.DBus";
const BUS_PATH: &str = "/org/freedesktop/DBus";

/// How long the portal has to give the request's path, once asked. The bus
/// itself waits 25 seconds for a reply. Waiting for the person has no
/// limit.
const ANSWER: Duration = Duration::from_secs(25);

/// How long the end of `App::run` waits, at most, for the portal to name
/// the requests still to be closed.
pub(super) const AT_EXIT: Duration = Duration::from_secs(5);

/// The version of the file chooser's interface that picks folders.
const FOLDERS_SINCE: u32 = 3;

/// Whether a request has an answer.
pub(super) enum Poll {
    Pending,
    /// The person chose these paths, or none (`None`: cancelled).
    Done(Option<Vec<PathBuf>>),
}

enum State {
    /// Waiting for the version of the file chooser's interface.
    Version(u32),
    /// Waiting for the request's path.
    Opening(u32),
    /// Waiting for the person.
    Waiting,
    Done,
}

/// A file dialog asked of the portal.
pub(super) struct Request {
    connection: Connection,
    kind: DialogKind,
    dialog: FileDialog,
    parent: String,
    token: String,
    state: State,
    /// The unique name of the portal's connection, from its first reply.
    owner: Option<String>,
    /// The request's path as the portal says it will be (it is made of
    /// our name and the token), and as it said it is.
    predicted: String,
    handle: Option<String>,
    /// When the portal must have answered, until it has.
    until: Option<Instant>,
    /// Answers that came before the request's path.
    early: Vec<Message>,
    /// Calls to the bus that have no answer yet.
    matches: Vec<u32>,
}

/// A failure of the bus, as the error of a dialog.
fn unusable(why: BusError) -> WindowError {
    WindowError::DialogService(why.0)
}

fn service(why: impl Into<String>) -> WindowError {
    WindowError::DialogService(why.into())
}

/// `text` up to its first nul: a string cannot hold one on the bus.
fn clean(text: &str) -> &str {
    text.split('\0').next().unwrap_or_default()
}

/// The title a dialog without one is given.
fn default_title(kind: DialogKind) -> &'static str {
    match kind {
        DialogKind::OpenFiles => "Open",
        DialogKind::PickFolder => "Select Folder",
        DialogKind::SaveFile => "Save",
    }
}

/// A glob that matches `extension` whatever the case of its letters, since
/// the portal's globs tell them apart and Windows' dialogs do not:
/// `*.[wW][aA][vV]`. A character a glob would take for its own is put in
/// brackets.
fn glob(extension: &str) -> String {
    let mut glob = String::from("*.");
    for c in extension.chars() {
        if c.is_ascii_alphabetic() {
            glob.push('[');
            glob.push(c.to_ascii_lowercase());
            glob.push(c.to_ascii_uppercase());
            glob.push(']');
        } else if matches!(c, '*' | '?' | '[' | ']' | '\\') {
            glob.push('[');
            glob.push(c);
            glob.push(']');
        } else {
            glob.push(c);
        }
    }
    glob
}

/// A filter as the portal takes it: `(sa(us))`, with patterns of kind 0
/// (globs).
fn filter_value(filter: &FileFilter) -> Value {
    let mut patterns: Vec<String> = filter
        .extensions
        .iter()
        .map(|extension| clean(extension))
        .filter(|extension| !extension.is_empty())
        .map(glob)
        .collect();
    if patterns.is_empty() {
        patterns.push("*".to_owned());
    }
    Value::Struct(vec![
        Value::text(clean(&filter.name)),
        Value::Array {
            element: "(us)".into(),
            items: patterns
                .into_iter()
                .map(|pattern| Value::Struct(vec![Value::UInt32(0), Value::Str(pattern)]))
                .collect(),
        },
    ])
}

/// A folder as the portal takes it: the bytes of an absolute path and a
/// nul. A folder that is not there is left to the portal's choice, as on
/// Windows.
fn folder_value(folder: &Path) -> Option<Value> {
    use std::os::unix::ffi::OsStrExt as _;
    let folder = std::path::absolute(folder)
        .ok()
        .filter(|folder| folder.is_dir())?;
    let mut bytes = folder.as_os_str().as_bytes().to_vec();
    if bytes.contains(&0) {
        return None;
    }
    bytes.push(0);
    Some(Value::Array {
        element: "y".into(),
        items: bytes.into_iter().map(Value::Byte).collect(),
    })
}

/// The options of `OpenFile` or `SaveFile` for `dialog`.
fn options(kind: DialogKind, dialog: &FileDialog, token: &str) -> Vec<(String, Value)> {
    let mut options = vec![
        ("handle_token".to_owned(), Value::text(token)),
        ("modal".to_owned(), Value::Bool(true)),
    ];
    match kind {
        DialogKind::OpenFiles => {
            if dialog.multiple {
                options.push(("multiple".to_owned(), Value::Bool(true)));
            }
        }
        DialogKind::PickFolder => options.push(("directory".to_owned(), Value::Bool(true))),
        DialogKind::SaveFile => {
            if let Some(name) = &dialog.file_name {
                options.push(("current_name".to_owned(), Value::text(clean(name))));
            }
        }
    }
    if kind != DialogKind::PickFolder && !dialog.filters.is_empty() {
        let filters: Vec<Value> = dialog.filters.iter().map(filter_value).collect();
        options.push(("current_filter".to_owned(), filters[0].clone()));
        options.push((
            "filters".to_owned(),
            Value::Array {
                element: "(sa(us))".into(),
                items: filters,
            },
        ));
    }
    if let Some(folder) = dialog.folder.as_deref().and_then(folder_value) {
        options.push(("current_folder".to_owned(), folder));
    }
    options
}

/// A name the save dialog was given with no extension, with the one the
/// dialog asks for added, unless a file of that name exists: the system's
/// dialog asked about overwriting the name it showed, not this one.
fn with_default_extension(path: PathBuf, dialog: &FileDialog) -> PathBuf {
    let Some(extension) = dialog
        .default_extension()
        .filter(|extension| !extension.is_empty())
    else {
        return path;
    };
    if path.extension().is_some() {
        return path;
    }
    let mut name = path.clone().into_os_string();
    name.push(".");
    name.push(extension);
    let named = PathBuf::from(name);
    if named.symlink_metadata().is_ok() {
        path
    } else {
        named
    }
}

/// What a call that failed says, in words for a person. `asked` is whether
/// it was the question of the chooser's version, where "no such interface"
/// means no backend.
fn failure(message: &Message, asked: bool) -> WindowError {
    let name = message.error_name.as_deref().unwrap_or_default();
    let detail: String = message
        .body
        .first()
        .and_then(Value::as_str)
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect();
    match name {
        "org.freedesktop.DBus.Error.ServiceUnknown"
        | "org.freedesktop.DBus.Error.NameHasNoOwner" => service(
            "no desktop portal answers on the session bus (org.freedesktop.portal.Desktop \
                 is not running and cannot be started): install xdg-desktop-portal and the \
                 backend of your desktop",
        ),
        "org.freedesktop.DBus.Error.UnknownInterface"
        | "org.freedesktop.DBus.Error.UnknownObject"
        | "org.freedesktop.DBus.Error.UnknownProperty"
        | "org.freedesktop.DBus.Error.InvalidArgs"
            if asked =>
        {
            service(
                "the desktop portal has no file chooser: install the xdg-desktop-portal \
                 backend of your desktop (-gtk, -gnome, -kde...)",
            )
        }
        _ => service(format!("the desktop portal answered {name}: {detail}")),
    }
}

impl Request {
    /// Asks the portal for a dialog of `kind` for `dialog`, whose parent is
    /// the X window `parent`.
    pub(super) fn start(
        endpoint: Endpoint,
        kind: DialogKind,
        dialog: &FileDialog,
        parent: u32,
    ) -> Result<Request, WindowError> {
        let connection = Connection::open(endpoint).map_err(unusable)?;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let token = format!("manguebyte_{}_{nanos}", std::process::id());
        // The portal makes the request's path of the caller's name, with
        // the colon dropped and the dots turned into underscores.
        let sender = connection
            .unique_name()
            .trim_start_matches(':')
            .replace('.', "_");
        let predicted = format!("/org/freedesktop/portal/desktop/request/{sender}/{token}");
        let mut request = Request {
            connection,
            kind,
            dialog: dialog.clone(),
            parent: format!("x11:{parent:x}"),
            token,
            state: State::Done,
            owner: None,
            predicted,
            handle: None,
            until: Some(Instant::now() + ANSWER),
            early: Vec::new(),
            matches: Vec::new(),
        };
        // Both rules before the question, so that nothing is missed; the
        // bus handles a client's messages in order.
        let rules = [
            format!("type='signal',interface='{REQUEST}',member='Response'"),
            format!(
                "type='signal',sender='{BUS}',interface='{BUS}',member='NameOwnerChanged',\
                 arg0='{PORTAL}'"
            ),
        ];
        for rule in rules {
            let serial = request.call(BUS, BUS_PATH, BUS, "AddMatch", vec![Value::Str(rule)])?;
            request.matches.push(serial);
        }
        // The version tells whether there is a file chooser at all, and what
        // it can do; asking starts the portal if the bus can.
        let serial = request.call(
            PORTAL,
            PORTAL_PATH,
            PROPERTIES,
            "Get",
            vec![Value::text(CHOOSER), Value::text("version")],
        )?;
        request.state = State::Version(serial);
        Ok(request)
    }

    fn call(
        &mut self,
        destination: &str,
        path: &str,
        interface: &str,
        member: &str,
        body: Vec<Value>,
    ) -> Result<u32, WindowError> {
        let serial = self.connection.next_serial();
        let message = Message::call(serial, destination, path, interface, member, body);
        self.connection.send(&message).map_err(unusable)?;
        Ok(serial)
    }

    /// The descriptor that says the bus has said something.
    pub(super) fn descriptor(&self) -> std::os::fd::BorrowedFd<'_> {
        self.connection.descriptor()
    }

    /// When the portal must have answered, while it has not.
    pub(super) fn until(&self) -> Option<Instant> {
        self.until
    }

    /// Reads what the bus has said, without waiting.
    pub(super) fn poll(&mut self) -> Result<Poll, WindowError> {
        loop {
            if matches!(self.state, State::Done) {
                return Ok(Poll::Pending);
            }
            if self.until.is_some_and(|until| Instant::now() >= until) {
                return Err(service("the desktop portal did not answer in time"));
            }
            let Some(message) = self.connection.receive().map_err(unusable)? else {
                return Ok(Poll::Pending);
            };
            let done = match message.kind {
                Kind::MethodReturn | Kind::Error => self.reply(message)?,
                Kind::Signal => self.signal(&message)?,
                Kind::MethodCall => None,
            };
            if let Some(paths) = done {
                self.state = State::Done;
                return Ok(Poll::Done(paths));
            }
        }
    }

    /// An answer to one of our calls.
    fn reply(&mut self, message: Message) -> Result<Option<Option<Vec<PathBuf>>>, WindowError> {
        let Some(serial) = message.reply_serial else {
            return Ok(None);
        };
        if let Some(at) = self.matches.iter().position(|&asked| asked == serial) {
            self.matches.remove(at);
            if message.kind == Kind::Error {
                return Err(service(format!(
                    "the session bus refused a request: {}",
                    message.error_name.unwrap_or_default()
                )));
            }
            return Ok(None);
        }
        match self.state {
            State::Version(asked) if asked == serial => {
                if message.kind == Kind::Error {
                    return Err(failure(&message, true));
                }
                let version = message
                    .body
                    .first()
                    .map(Value::unwrapped)
                    .and_then(Value::as_u32)
                    .ok_or_else(|| service("the desktop portal gave no version of its chooser"))?;
                if self.kind == DialogKind::PickFolder && version < FOLDERS_SINCE {
                    return Err(service(format!(
                        "the desktop portal's file chooser is too old to pick folders \
                         (version {version}, folders need {FOLDERS_SINCE})"
                    )));
                }
                // Only what this name says, from now on.
                self.owner = Some(
                    message
                        .sender
                        .ok_or_else(|| service("the bus did not say who answered"))?,
                );
                let member = if self.kind == DialogKind::SaveFile {
                    "SaveFile"
                } else {
                    "OpenFile"
                };
                let title = self
                    .dialog
                    .title
                    .as_deref()
                    .map_or_else(|| default_title(self.kind), clean);
                let body = vec![
                    Value::Str(self.parent.clone()),
                    Value::text(title),
                    Value::vardict(options(self.kind, &self.dialog, &self.token)),
                ];
                let serial = self.call(PORTAL, PORTAL_PATH, CHOOSER, member, body)?;
                self.state = State::Opening(serial);
                self.until = Some(Instant::now() + ANSWER);
                Ok(None)
            }
            State::Opening(asked) if asked == serial => {
                if message.kind == Kind::Error {
                    return Err(failure(&message, false));
                }
                let Some(Value::Path(handle)) = message.body.first() else {
                    return Err(service("the desktop portal did not name the request"));
                };
                self.handle = Some(handle.clone());
                self.state = State::Waiting;
                self.until = None;
                // What came before the name is read now.
                for early in std::mem::take(&mut self.early) {
                    if let Some(done) = self.signal(&early)? {
                        return Ok(Some(done));
                    }
                }
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    /// A signal of the bus or of the portal.
    fn signal(&mut self, message: &Message) -> Result<Option<Option<Vec<PathBuf>>>, WindowError> {
        if message.is_signal(BUS, "NameOwnerChanged") {
            if message.sender.as_deref() != Some(BUS) {
                return Ok(None);
            }
            let names: Vec<&str> = message.body.iter().filter_map(Value::as_str).collect();
            if let [name, old, new] = names[..] {
                if name == PORTAL && Some(old) == self.owner.as_deref() && new != old {
                    return Err(service("the desktop portal left the session bus"));
                }
            }
            return Ok(None);
        }
        if !message.is_signal(REQUEST, "Response") {
            return Ok(None);
        }
        // Only the portal we asked, about the request it gave us: any
        // program on the bus may send us a signal.
        if self.owner.is_none() || message.sender != self.owner {
            return Ok(None);
        }
        let path = message.path.as_deref();
        match &self.handle {
            Some(handle) if path != Some(handle) => return Ok(None),
            None if path == Some(self.predicted.as_str()) => {
                // Before the portal has said the request's path.
                self.early.push(message.clone());
                return Ok(None);
            }
            None => return Ok(None),
            Some(_) => {}
        }
        let [Value::UInt32(code), results] = &message.body[..] else {
            return Err(service("the desktop portal's answer is not a response"));
        };
        match code {
            0 => {
                let uris = match results.lookup("uris") {
                    Some(Value::Array { items, .. }) => items.as_slice(),
                    _ => return Err(service("the desktop portal chose nothing")),
                };
                let mut paths = Vec::new();
                for uri in uris {
                    let path = uri
                        .as_str()
                        .and_then(|uri| super::xdnd::path(uri.as_bytes(), b""));
                    match path {
                        Some(path) => paths.push(path),
                        None => {
                            return Err(service(
                                "the desktop portal chose a place that is not a file on this \
                                 machine",
                            ));
                        }
                    }
                }
                if self.kind == DialogKind::SaveFile {
                    paths = paths
                        .into_iter()
                        .map(|path| with_default_extension(path, &self.dialog))
                        .collect();
                }
                Ok(Some(Some(paths)))
            }
            // 1 is the cancel button. 2 is "ended some other way", which the
            // GTK backend answers to Escape and to closing the dialog's
            // window (seen on Xfce, for all three dialogs): the person
            // dismissed it, which is nothing to report as a failure. A
            // backend that fails says so as an error of the call, or by
            // leaving the bus.
            _ => Ok(Some(None)),
        }
    }

    /// Closes the dialog, as when its window goes: the portal is told, and
    /// no answer is wanted. A request the portal has not named yet cannot be
    /// closed yet, and its dialog may still come up: it is given back, to be
    /// kept, with its connection, until the portal names it
    /// ([`Request::settle`]).
    pub(super) fn cancel(mut self) -> Option<Request> {
        match self.state {
            // `OpenFile` has been asked: the dialog may be on its way.
            State::Opening(_) => (!self.settle()).then_some(self),
            State::Waiting => {
                self.close();
                None
            }
            // Nothing was asked of the file chooser yet, or it answered.
            State::Version(_) | State::Done => None,
        }
    }

    /// For a request being closed: reads what the bus has said, and closes
    /// the dialog once the portal has named it. True when nothing is left to
    /// do.
    pub(super) fn settle(&mut self) -> bool {
        match self.poll() {
            Ok(Poll::Pending) if matches!(self.state, State::Opening(_)) => false,
            Ok(Poll::Pending) => {
                self.close();
                true
            }
            // Answered already, refused, or not named in time (then the bus
            // itself has given up on the call): the dialog is gone either
            // way.
            Ok(Poll::Done(_)) | Err(_) => true,
        }
    }

    /// Asks the portal to close the request it named.
    fn close(&mut self) {
        if let (Some(owner), Some(handle), State::Waiting) =
            (self.owner.clone(), self.handle.clone(), &self.state)
        {
            let serial = self.connection.next_serial();
            let mut close = Message::call(serial, &owner, &handle, REQUEST, "Close", Vec::new());
            close.flags = NO_REPLY_EXPECTED;
            // The bus may be gone: nothing is left to do about it.
            let _ = self.connection.send(&close);
        }
        self.state = State::Done;
    }
}

// Where the session bus is, in a test that has its own.
#[cfg(test)]
thread_local! {
    static TEST_BUS: std::cell::RefCell<Option<Endpoint>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(super) fn use_bus_once(endpoint: Endpoint) {
    TEST_BUS.with(|bus| *bus.borrow_mut() = Some(endpoint));
}

fn session_bus() -> Endpoint {
    #[cfg(test)]
    if let Some(endpoint) = TEST_BUS.with(|bus| bus.borrow_mut().take()) {
        return endpoint;
    }
    Endpoint::Session
}

/// Disables the window for as long as a dialog of it is open.
struct Modal<'a> {
    platform: &'a X11Platform,
}

impl<'a> Modal<'a> {
    fn enter(platform: &'a X11Platform, inner: &Inner) -> Modal<'a> {
        platform.modal.set(platform.modal.get().saturating_add(1));
        // What the window held goes to the dialog, as when a disabled
        // window loses the mouse and the keyboard on Win32: a drag ends
        // and held keys are released.
        let _ = platform.connection.ungrab_pointer(CURRENT_TIME);
        platform.release_held(inner);
        if inner.holds_pointer() {
            inner.input(RawInput::CaptureLost);
        }
        // A drag over the window ends too: its data, coming while the
        // dialog is open, would otherwise reach the handler.
        if let Some(top) = &platform.top {
            platform.cancel_drag(inner, top);
        }
        let _ = x11rb::connection::Connection::flush(&platform.connection);
        Modal { platform }
    }
}

impl Drop for Modal<'_> {
    fn drop(&mut self) {
        self.platform
            .modal
            .set(self.platform.modal.get().saturating_sub(1));
    }
}

impl X11Platform {
    /// Shows a dialog for this application window, and runs the
    /// application's loop until the person answers.
    pub(crate) fn dialog(
        &self,
        inner: &Inner,
        kind: DialogKind,
        dialog: &FileDialog,
    ) -> Result<Option<Vec<PathBuf>>, WindowError> {
        // A window inside a host runs on the host's loop, which this call
        // cannot run: waiting here would stop the host's interface for as
        // long as the person takes.
        if self.top.is_none() {
            return Err(WindowError::Unavailable(
                "file dialogs in a window inside a host",
            ));
        }
        let window = self.id().ok_or(WindowError::Closed)?;
        let app = inner
            .application()
            .ok_or_else(|| refused("finding the application"))?;
        let x11 = app
            .x11()
            .ok_or_else(|| refused("finding the application"))?;
        let request = Request::start(session_bus(), kind, dialog, window)?;
        let modal = Modal::enter(self, inner);
        let result = self.wait_for_answer(inner, app, x11, request);
        // Input that came while the dialog was open may still wait, read or
        // not, when the answer is read: it is dropped while the window is
        // still disabled, so that no click, key or close request meant for
        // the dialog's time reaches the handler after it.
        self.drop_pending_input(inner);
        drop(modal);
        result
    }

    /// Runs the loop until the request has an answer, or the window or
    /// application ends it. A request ended before the portal has named it
    /// goes to the application, which closes it when the portal does.
    fn wait_for_answer(
        &self,
        inner: &Inner,
        app: &crate::app::AppInner,
        x11: &super::app::X11App,
        mut request: Request,
    ) -> Result<Option<Vec<PathBuf>>, WindowError> {
        loop {
            // The window was closed, or the application asked to quit:
            // the dialog goes with them.
            if !inner.is_open() || app.quitting() {
                x11.close_dialog(request);
                return Ok(None);
            }
            match request.poll() {
                Ok(Poll::Done(paths)) => return Ok(paths),
                Ok(Poll::Pending) => {}
                Err(why) => {
                    x11.close_dialog(request);
                    return Err(why);
                }
            }
            // What the window has to hear, then everyone's turn. Events
            // already read from the server do not wake the wait, so they are
            // handled first.
            self.drain(inner);
            let _ = x11rb::connection::Connection::flush(&self.connection);
            let windows = app.windows();
            let waited = x11.pump(&windows, Some(request.descriptor()), request.until());
            drop(windows);
            if let Err(why) = waited {
                x11.close_dialog(request);
                return Err(why);
            }
        }
    }

    /// Handles what the window's connection holds, a few turns at most.
    fn drain(&self, inner: &Inner) {
        for _ in 0..8 {
            if self.turn(inner, || {}) < EVENTS_PER_TURN {
                break;
            }
        }
    }

    /// Takes in everything the server sent the window up to now (a round
    /// trip makes sure of it) and handles it while the window is disabled,
    /// which drops the input among it.
    fn drop_pending_input(&self, inner: &Inner) {
        if !inner.is_open() {
            return;
        }
        let synced = self
            .connection
            .get_input_focus()
            .ok()
            .and_then(|cookie| cookie.reply().ok());
        if synced.is_some() {
            self.drain(inner);
        }
    }
}

#[cfg(test)]
#[path = "dialog_tests.rs"]
mod tests;
