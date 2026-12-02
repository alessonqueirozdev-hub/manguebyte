//! An application's clipboard: the `CLIPBOARD` selection (ICCCM).
//!
//! X11 keeps no copy of what was copied. The program that copied owns the
//! selection and hands the text to whoever asks, so an application keeps a
//! connection of its own with a window that is never shown, which owns the
//! selection and answers from the application's loop. Large text goes a
//! piece at a time (`INCR`), either way.

use std::cell::{Cell, RefCell};
use std::os::fd::{AsFd, BorrowedFd};
use std::rc::Rc;
use std::time::{Duration, Instant};

use x11rb::connection::{Connection as _, RequestConnection as _};
use x11rb::protocol::Event as XEvent;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, CreateWindowAux, EventMask,
    PropMode, Property, PropertyNotifyEvent, SELECTION_NOTIFY_EVENT, SelectionNotifyEvent,
    SelectionRequestEvent, WindowClass,
};
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{CURRENT_TIME, NONE};

use super::connect::{self, Connection};
use super::refused;
use super::selection::{self, Data, Incoming, Step, TEXT_BYTES};
use super::wait::event_by;
use crate::window::WindowError;

x11rb::atom_manager! {
    /// The names of the server's that application windows use. All are
    /// standard ones (ICCCM, EWMH, XDND, MIME types): none is ours.
    pub(super) Atoms: AtomsCookie {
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
    }
}

/// How long a paste waits for the owner's next word before giving up.
const PATIENCE: Duration = Duration::from_secs(2);

/// How long a paste waits in all, however steadily the pieces come.
const LONGEST: Duration = Duration::from_secs(10);

/// The most bytes of text sent in one piece; longer text goes a piece at a
/// time. A server may take less in one request, and then less is sent.
const PIECE: usize = 1 << 16;

/// The most transfers of pieces under way at once, and how long one that
/// nobody takes from is kept.
const TRANSFERS: usize = 32;
const FORGOTTEN: Duration = Duration::from_secs(30);

/// The most properties one `MULTIPLE` request converts.
const MOST_TOGETHER: u32 = 64;

/// The text the application owns the selection with.
#[derive(Clone)]
struct Owned {
    text: Rc<str>,
    /// When the selection was taken, in the server's time.
    since: u32,
}

/// Text on its way to another program a piece at a time.
struct Outgoing {
    requestor: u32,
    property: Atom,
    type_: Atom,
    bytes: Rc<[u8]>,
    sent: usize,
    touched: Instant,
}

/// Why the owner of the selection gave nothing.
enum Failure {
    /// It refused the target.
    Refused,
    /// It said nothing in time, or the server is gone.
    Silent,
}

/// An application's own connection, which owns and asks for the clipboard.
pub(super) struct Clipboard {
    connection: Connection,
    /// A window never shown, which owns the selection.
    window: u32,
    root: u32,
    pub(super) atoms: Atoms,
    /// The most bytes sent in one piece.
    piece: usize,
    /// Whether the connection still works.
    alive: Cell<bool>,
    owned: RefCell<Option<Owned>>,
    outgoing: RefCell<Vec<Outgoing>>,
}

/// Whether the server's time `time` came before `than`. Its clock wraps
/// around, about every 50 days.
fn earlier(time: u32, than: u32) -> bool {
    (time.wrapping_sub(than) as i32) < 0
}

impl Clipboard {
    /// Connects to the server for an application.
    pub(super) fn new() -> Result<Clipboard, WindowError> {
        let (connection, screen) = connect::connect()?;
        let root = connection
            .setup()
            .roots
            .get(screen)
            .map(|screen| screen.root)
            .ok_or_else(|| refused("finding the screen"))?;
        let atoms = Atoms::new(&connection)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .ok_or_else(|| refused("InternAtom"))?;
        let window = new_window(&connection, root)?;
        let piece = PIECE.min(connection.maximum_request_bytes() / 2);
        Ok(Clipboard {
            connection,
            window,
            root,
            atoms,
            piece,
            alive: Cell::new(true),
            owned: RefCell::new(None),
            outgoing: RefCell::new(Vec::new()),
        })
    }

    /// The connection's descriptor, for the application's loop to wait on,
    /// while it works.
    pub(super) fn descriptor(&self) -> Option<BorrowedFd<'_>> {
        self.alive.get().then(|| self.connection.stream().as_fd())
    }

    /// Handles everything the server sent, without waiting. Nothing here
    /// calls the application.
    pub(super) fn pump(&self) {
        if !self.alive.get() {
            return;
        }
        loop {
            match self.connection.poll_for_event() {
                Ok(Some(event)) => self.handle(event),
                Ok(None) => break,
                Err(_) => {
                    self.alive.set(false);
                    return;
                }
            }
        }
        if self.connection.flush().is_err() {
            self.alive.set(false);
        }
    }

    /// Takes the selection with `text`.
    pub(super) fn write(&self, text: &str) -> Result<(), WindowError> {
        if !self.alive.get() {
            return Err(refused("connecting to the X server"));
        }
        let result = self.take_selection(text);
        // What arrived while we waited for the server.
        self.pump();
        result
    }

    fn take_selection(&self, text: &str) -> Result<(), WindowError> {
        let since = self.time().ok_or_else(|| refused("SetSelectionOwner"))?;
        let before = self.owned.replace(Some(Owned {
            text: Rc::from(text),
            since,
        }));
        let taken = self
            .connection
            .set_selection_owner(self.window, self.atoms.CLIPBOARD, since)
            .is_ok()
            && self.owner() == Some(self.window);
        if !taken {
            *self.owned.borrow_mut() = before;
            return Err(refused("SetSelectionOwner"));
        }
        Ok(())
    }

    /// The text on the clipboard, whoever owns it.
    pub(super) fn read(&self) -> Option<String> {
        if !self.alive.get() {
            return None;
        }
        let text = self.paste();
        self.pump();
        text
    }

    fn paste(&self) -> Option<String> {
        let owner = self.owner()?;
        if owner == NONE {
            return None;
        }
        if owner == self.window {
            let owned = self.owned.borrow();
            return owned
                .as_ref()
                .map(|owned| selection::limit_text(&owned.text));
        }
        let end = Instant::now() + LONGEST;
        // A window for this paste alone, so that nothing a slow owner sends
        // for an earlier one can be taken for it.
        let requestor = new_window(&self.connection, self.root).ok()?;
        let data = match self.ask(requestor, self.atoms.UTF8_STRING, end) {
            Err(Failure::Refused) => self.ask(requestor, AtomEnum::STRING.into(), end),
            answer => answer,
        };
        let _ = self.connection.destroy_window(requestor);
        let data = data.ok()?;
        if data.type_ == u32::from(AtomEnum::STRING) {
            Some(selection::latin1_text(&data.bytes))
        } else {
            Some(selection::utf8_text(&data.bytes))
        }
    }

    /// Asks the selection's owner for `target` and waits for it.
    fn ask(&self, requestor: u32, target: Atom, end: Instant) -> Result<Data, Failure> {
        let selection = self.atoms.CLIPBOARD;
        let time = self.time().ok_or(Failure::Silent)?;
        let mut incoming = Incoming::new(requestor, selection, self.atoms.INCR, TEXT_BYTES);
        self.connection
            .convert_selection(requestor, selection, target, selection, time)
            .map_err(|_| Failure::Silent)?;
        let mut deadline = end.min(Instant::now() + PATIENCE);
        loop {
            let event = event_by(&self.connection, deadline).map_err(|()| {
                self.alive.set(false);
                Failure::Silent
            })?;
            let step = match event.ok_or(Failure::Silent)? {
                XEvent::SelectionNotify(notify)
                    if notify.requestor == requestor && notify.target == target =>
                {
                    deadline = end.min(Instant::now() + PATIENCE);
                    incoming.answered(&self.connection, notify.property)
                }
                XEvent::PropertyNotify(property) if property.window == requestor => {
                    deadline = end.min(Instant::now() + PATIENCE);
                    incoming.changed(&self.connection, &property)
                }
                // Others may ask us for things meanwhile.
                event => {
                    self.handle(event);
                    Step::Waiting
                }
            };
            match step {
                Step::Done(data) => return data.ok_or(Failure::Refused),
                // Something else kept the connection busy for too long.
                Step::Waiting if Instant::now() >= end => return Err(Failure::Silent),
                Step::Waiting => {}
            }
        }
    }

    /// The window that owns the clipboard now, or `NONE`.
    fn owner(&self) -> Option<u32> {
        self.connection
            .get_selection_owner(self.atoms.CLIPBOARD)
            .ok()?
            .reply()
            .ok()
            .map(|reply| reply.owner)
    }

    /// The server's time now, which ICCCM wants for taking and asking for a
    /// selection: that of a change of nothing to a property of our window.
    fn time(&self) -> Option<u32> {
        let property = self.atoms.TIMESTAMP;
        self.connection
            .change_property8(
                PropMode::APPEND,
                self.window,
                property,
                AtomEnum::INTEGER,
                &[],
            )
            .ok()?;
        let deadline = Instant::now() + PATIENCE;
        loop {
            let event = event_by(&self.connection, deadline)
                .map_err(|()| self.alive.set(false))
                .ok()??;
            match event {
                XEvent::PropertyNotify(notify)
                    if notify.window == self.window && notify.atom == property =>
                {
                    return Some(notify.time);
                }
                event => self.handle(event),
            }
        }
    }

    fn handle(&self, event: XEvent) {
        match event {
            XEvent::SelectionRequest(request) => self.request(request),
            XEvent::SelectionClear(clear)
                if clear.owner == self.window && clear.selection == self.atoms.CLIPBOARD =>
            {
                let mut owned = self.owned.borrow_mut();
                // Not a notice of a loss we have since made good.
                if owned
                    .as_ref()
                    .is_some_and(|owned| !earlier(clear.time, owned.since))
                {
                    *owned = None;
                }
            }
            XEvent::PropertyNotify(property) => self.taken(&property),
            XEvent::DestroyNotify(destroy) => self
                .outgoing
                .borrow_mut()
                .retain(|outgoing| outgoing.requestor != destroy.window),
            // A requestor that went away makes requests of ours fail.
            _ => {}
        }
    }

    /// Another program asks for the selection.
    fn request(&self, request: SelectionRequestEvent) {
        // An old program names no property: the target serves as one.
        let property = if request.property == NONE {
            request.target
        } else {
            request.property
        };
        let owned = self.owned.borrow().clone().filter(|owned| {
            request.owner == self.window
                && request.selection == self.atoms.CLIPBOARD
                && (request.time == CURRENT_TIME || !earlier(request.time, owned.since))
        });
        let given = owned.is_some_and(|owned| {
            if request.target != self.atoms.MULTIPLE {
                self.convert(&owned, request.requestor, property, request.target)
            } else {
                request.property != NONE
                    && self.convert_all(&owned, request.requestor, request.property)
            }
        });
        let notify = SelectionNotifyEvent {
            response_type: SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: request.time,
            requestor: request.requestor,
            selection: request.selection,
            target: request.target,
            property: if given { property } else { NONE },
        };
        let _ = self
            .connection
            .send_event(false, request.requestor, EventMask::NO_EVENT, notify);
        let _ = self.connection.flush();
    }

    /// Writes the selection as `target` to `property` of `requestor`.
    fn convert(&self, owned: &Owned, requestor: u32, property: Atom, target: Atom) -> bool {
        let atoms = &self.atoms;
        if target == atoms.TARGETS {
            let targets = [
                atoms.TARGETS,
                atoms.MULTIPLE,
                atoms.TIMESTAMP,
                atoms.UTF8_STRING,
                atoms.TEXT_PLAIN_UTF8,
                atoms.TEXT_PLAIN,
                atoms.TEXT,
                AtomEnum::STRING.into(),
            ];
            return self
                .connection
                .change_property32(
                    PropMode::REPLACE,
                    requestor,
                    property,
                    AtomEnum::ATOM,
                    &targets,
                )
                .is_ok();
        }
        if target == atoms.TIMESTAMP {
            return self
                .connection
                .change_property32(
                    PropMode::REPLACE,
                    requestor,
                    property,
                    AtomEnum::INTEGER,
                    &[owned.since],
                )
                .is_ok();
        }
        let utf8 = [atoms.UTF8_STRING, atoms.TEXT_PLAIN_UTF8, atoms.TEXT_PLAIN];
        let (type_, bytes): (Atom, Rc<[u8]>) = if utf8.contains(&target) {
            (target, Rc::from(owned.text.as_bytes()))
        } else if target == atoms.TEXT {
            // `TEXT` asks for whatever text the owner likes best.
            (atoms.UTF8_STRING, Rc::from(owned.text.as_bytes()))
        } else if target == u32::from(AtomEnum::STRING) {
            (target, selection::to_latin1(&owned.text).into())
        } else {
            return false;
        };
        self.send(requestor, property, type_, bytes)
    }

    /// A `MULTIPLE` request: `property` of `requestor` lists pairs of a
    /// target and a property for it. Those that cannot be done are marked
    /// with no property.
    fn convert_all(&self, owned: &Owned, requestor: u32, property: Atom) -> bool {
        let pairs: Option<Vec<u32>> = self
            .connection
            .get_property(
                false,
                requestor,
                property,
                AtomEnum::ANY,
                0,
                MOST_TOGETHER * 2,
            )
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .and_then(|reply| reply.value32().map(Iterator::collect));
        let Some(mut pairs) = pairs else {
            return false;
        };
        for pair in pairs.chunks_exact_mut(2) {
            let (target, into) = (pair[0], pair[1]);
            let done = into != NONE
                && target != self.atoms.MULTIPLE
                && self.convert(owned, requestor, into, target);
            if !done {
                pair[1] = NONE;
            }
        }
        self.connection
            .change_property32(
                PropMode::REPLACE,
                requestor,
                property,
                self.atoms.ATOM_PAIR,
                &pairs,
            )
            .is_ok()
    }

    /// Writes `bytes` to `property` of `requestor`, or starts sending them
    /// a piece at a time.
    fn send(&self, requestor: u32, property: Atom, type_: Atom, bytes: Rc<[u8]>) -> bool {
        if bytes.len() <= self.piece {
            return self
                .connection
                .change_property8(PropMode::REPLACE, requestor, property, type_, &bytes)
                .is_ok();
        }
        let mut outgoing = self.outgoing.borrow_mut();
        outgoing.retain(|transfer| {
            transfer.touched.elapsed() < FORGOTTEN
                && (transfer.requestor, transfer.property) != (requestor, property)
        });
        if outgoing.len() >= TRANSFERS {
            return false;
        }
        // The requestor deletes the property each time it is ready for the
        // next piece. Selecting events on its window is a choice of this
        // connection only.
        let watch = ChangeWindowAttributesAux::new()
            .event_mask(EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY);
        let length = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
        let started = self
            .connection
            .change_window_attributes(requestor, &watch)
            .is_ok()
            && self
                .connection
                .change_property32(
                    PropMode::REPLACE,
                    requestor,
                    property,
                    self.atoms.INCR,
                    &[length],
                )
                .is_ok();
        if started {
            outgoing.push(Outgoing {
                requestor,
                property,
                type_,
                bytes,
                sent: 0,
                touched: Instant::now(),
            });
        }
        started
    }

    /// A requestor took a piece: the next goes, an empty one at the end.
    fn taken(&self, event: &PropertyNotifyEvent) {
        if event.state != Property::DELETE {
            return;
        }
        let mut outgoing = self.outgoing.borrow_mut();
        let Some(index) = outgoing.iter().position(|transfer| {
            (transfer.requestor, transfer.property) == (event.window, event.atom)
        }) else {
            return;
        };
        let transfer = &mut outgoing[index];
        let rest = transfer.bytes.get(transfer.sent..).unwrap_or_default();
        let piece = &rest[..rest.len().min(self.piece)];
        let _ = self.connection.change_property8(
            PropMode::REPLACE,
            transfer.requestor,
            transfer.property,
            transfer.type_,
            piece,
        );
        let last = piece.is_empty();
        transfer.sent += piece.len();
        transfer.touched = Instant::now();
        if last {
            let done = outgoing.remove(index);
            if !outgoing
                .iter()
                .any(|other| other.requestor == done.requestor)
            {
                let none = ChangeWindowAttributesAux::new().event_mask(EventMask::NO_EVENT);
                let _ = self
                    .connection
                    .change_window_attributes(done.requestor, &none);
            }
        }
        let _ = self.connection.flush();
    }
}

/// A window on `root` that is never shown, told of changes to its
/// properties.
fn new_window(connection: &Connection, root: u32) -> Result<u32, WindowError> {
    let window = connection
        .generate_id()
        .map_err(|_| refused("generate_id"))?;
    let aux = CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE);
    connection
        .create_window(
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
            &aux,
        )
        .ok()
        .and_then(|cookie| cookie.check().ok())
        .ok_or_else(|| refused("CreateWindow"))?;
    Ok(window)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_servers_time_wraps_around() {
        assert!(earlier(1, 2));
        assert!(!earlier(2, 1));
        assert!(!earlier(7, 7));
        assert!(earlier(u32::MAX - 5, 3));
        assert!(!earlier(3, u32::MAX - 5));
    }
}
