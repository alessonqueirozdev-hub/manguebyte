//! Files and text dropped onto an application window by another program,
//! through the XDND protocol, version 5 (and 3 and 4, which sources still
//! speak).
//!
//! The source tells the window of the drag with client messages. At the
//! first position the window asks the source for the data, the list of
//! files first and then the text, as properties of its own (see
//! [`selection`](super::selection)); when they have come, the window's
//! handler hears of the drag and its answer goes back to the source.
//! Nothing here waits for the source: a source that never sends the data
//! gets no answer, and its drag ends when it says the drag left, drops, or
//! destroys its window.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;

use x11rb::NONE;
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ConnectionExt as _, EventMask,
    PropertyNotifyEvent, SelectionNotifyEvent,
};

use super::clipboard::Atoms;
use super::selection::{self, Data, Incoming, Step, TEXT_BYTES};
use super::{TopLevel, X11Platform};
use crate::drag::{DragData, MAX_DRAGGED_FILES, RawDrag};
use crate::event::{Handled, Modifiers, PhysicalPoint};
use crate::window::Inner;

/// The version of XDND the window says it speaks.
pub(super) const VERSION: u32 = 5;

/// The oldest version a source may speak.
const OLDEST: u32 = 3;

/// The most types read from a source's list.
const MOST_TYPES: u32 = 256;

/// The most bytes of a list of files read from a source; a file beyond them
/// is left out.
const URI_LIST_BYTES: usize = 4 << 20;

/// What is asked for.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Files,
    Text,
}

/// The drag over a window, from the source's first word to its last.
pub(super) struct Drag {
    source: u32,
    /// The window the drag is over. Kept here, as the window's own id is
    /// gone once it has closed, and the source is still owed its answers.
    window: u32,
    /// What is still to be asked for.
    wanted: VecDeque<(Kind, Atom)>,
    /// The request under way.
    asking: Option<(Kind, Atom, Incoming)>,
    /// The time the request under way was made with, which the source
    /// gives back in its answer.
    asked_at: u32,
    data: DragData,
    /// Whether the data has been asked for.
    asked: bool,
    /// Whether the data has all come and the window been told of the drag.
    told: bool,
    /// The last position, with the keys then held.
    at: PhysicalPoint,
    modifiers: Modifiers,
    /// Whether the source offers a link rather than a copy.
    link: bool,
    /// Whether a position waits for its answer.
    owes_status: bool,
    /// Whether the drag was dropped before the data came.
    dropped: bool,
    /// Whether the window takes the drag, by its last answer.
    taken: bool,
}

/// What to ask for, in order, of a source that offers `types`: the list of
/// files, then the text in the best type there is.
fn wanted(atoms: &Atoms, types: &[Atom]) -> VecDeque<(Kind, Atom)> {
    let mut wanted = VecDeque::new();
    if types.contains(&atoms.URI_LIST) {
        wanted.push_back((Kind::Files, atoms.URI_LIST));
    }
    let texts = [
        atoms.UTF8_STRING,
        atoms.TEXT_PLAIN_UTF8,
        atoms.TEXT_PLAIN,
        AtomEnum::STRING.into(),
        atoms.TEXT,
    ];
    if let Some(&text) = texts.iter().find(|text| types.contains(text)) {
        wanted.push_back((Kind::Text, text));
    }
    wanted
}

/// The files of a `text/uri-list` (RFC 2483): one URI to a line, with lines
/// that start with `#` as comments. A `file` URI of this machine, named
/// `host`, gives its path; any other gives nothing. At most
/// [`MAX_DRAGGED_FILES`].
fn files(list: &[u8], host: &[u8]) -> Vec<PathBuf> {
    list.split(|&byte| byte == b'\n' || byte == b'\r' || byte == 0)
        .filter(|line| !line.starts_with(b"#"))
        .filter_map(|line| path(line, host))
        .take(MAX_DRAGGED_FILES)
        .collect()
}

/// The path a `file` URI of this machine names (RFC 8089).
pub(super) fn path(uri: &[u8], host: &[u8]) -> Option<PathBuf> {
    let (scheme, rest) = uri.split_at_checked(5)?;
    if !scheme.eq_ignore_ascii_case(b"file:") {
        return None;
    }
    let path = match rest.strip_prefix(b"//") {
        Some(rest) => {
            let slash = rest.iter().position(|&byte| byte == b'/')?;
            let (authority, path) = rest.split_at(slash);
            let here = authority.is_empty()
                || authority.eq_ignore_ascii_case(b"localhost")
                || authority.eq_ignore_ascii_case(host);
            here.then_some(path)?
        }
        None => rest,
    };
    if !path.starts_with(b"/") {
        return None;
    }
    let path = unescape(path);
    (!path.contains(&0)).then(|| PathBuf::from(OsString::from_vec(path)))
}

/// `bytes` with each `%` and two hexadecimal digits replaced by the byte
/// they name; anything else is kept as it is.
fn unescape(bytes: &[u8]) -> Vec<u8> {
    let digit = |byte: u8| char::from(byte).to_digit(16);
    let mut plain = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while let Some((&first, after)) = rest.split_first() {
        let escaped = match after {
            [high, low, ..] if first == b'%' => digit(*high).zip(digit(*low)),
            _ => None,
        };
        match escaped {
            // Two digits below 16 make a byte.
            Some((high, low)) => {
                plain.push((high * 16 + low) as u8);
                rest = &after[2..];
            }
            None => {
                plain.push(first);
                rest = after;
            }
        }
    }
    plain
}

impl X11Platform {
    /// A client message of XDND to an application window.
    pub(super) fn drag_message(&self, inner: &Inner, top: &TopLevel, message: &ClientMessageEvent) {
        if message.format != 32 || !inner.drops.get() {
            return;
        }
        let atoms = &top.clipboard.atoms;
        let data = message.data.as_data32();
        let source = data[0];
        if message.type_ == atoms.XdndEnter {
            self.drag_enter(inner, top, data);
            return;
        }
        // Everything else is about the drag under way.
        let Some(mut drag) = self.take_drag(top, |drag| drag.source == source) else {
            return;
        };
        if message.type_ == atoms.XdndPosition {
            let root = [data[2] >> 16, data[2] & 0xFFFF];
            // Root coordinates are signed, 16 bits each.
            self.drag_position(top, &mut drag, root.map(|v| v as u16 as i16));
            drag.link = data[4] == atoms.XdndActionLink;
            if drag.told {
                let answer = inner.drag(RawDrag::Over {
                    at: drag.at,
                    modifiers: drag.modifiers,
                });
                drag.taken = answer == Handled::Yes;
                self.send_status(top, &drag);
            } else {
                drag.owes_status = true;
                if !drag.asked {
                    drag.asked = true;
                    self.ask_next(inner, top, &mut drag, data[3]);
                }
            }
            self.keep_drag(inner, top, drag);
        } else if message.type_ == atoms.XdndLeave {
            self.drag_left(inner, top, drag);
        } else if message.type_ == atoms.XdndDrop {
            if drag.told {
                self.dropped(inner, top, drag);
            } else if drag.asked {
                drag.dropped = true;
                // The source's last word is its drop: a status now would
                // come after it.
                drag.owes_status = false;
                self.keep_drag(inner, top, drag);
            } else {
                // A drop with no position before it was never anywhere.
                self.send_finished(top, &drag, false);
                self.forget(&drag);
            }
        } else {
            self.keep_drag(inner, top, drag);
        }
    }

    fn drag_enter(&self, inner: &Inner, top: &TopLevel, data: [u32; 5]) {
        let [source, flags, first, second, third] = data;
        // An enter with no leave before it: the old drag is over.
        if let Some(old) = self.take_drag(top, |_| true) {
            self.drag_left(inner, top, old);
        }
        let version = flags >> 24;
        let Some(window) = self.id() else { return };
        // Not a root either, whose events this connection selects.
        let ours = [window, top.root, self.resources_root];
        if version < OLDEST || source == NONE || ours.contains(&source) {
            return;
        }
        let atoms = &top.clipboard.atoms;
        // More than three types are listed on the source's window.
        let types: Vec<Atom> = if flags & 1 != 0 {
            self.connection
                .get_property(
                    false,
                    source,
                    atoms.XdndTypeList,
                    AtomEnum::ATOM,
                    0,
                    MOST_TYPES,
                )
                .ok()
                .and_then(|cookie| cookie.reply().ok())
                .and_then(|reply| reply.value32().map(Iterator::collect))
                .unwrap_or_default()
        } else {
            [first, second, third]
                .into_iter()
                .filter(|&atom| atom != NONE)
                .collect()
        };
        // To hear if the source goes without a word. A choice of this
        // connection only.
        let watch = ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY);
        let _ = self.connection.change_window_attributes(source, &watch);
        *top.drag.borrow_mut() = Some(Drag {
            source,
            window,
            wanted: wanted(atoms, &types),
            asking: None,
            asked_at: 0,
            data: DragData::default(),
            asked: false,
            told: false,
            at: PhysicalPoint::new(0, 0),
            modifiers: Modifiers::NONE,
            link: false,
            owes_status: false,
            dropped: false,
            taken: false,
        });
    }

    /// Where the drag is now, from its position on the root window, and
    /// which keys are held.
    fn drag_position(&self, top: &TopLevel, drag: &mut Drag, [x, y]: [i16; 2]) {
        let Some(window) = self.id() else { return };
        if let Some(at) = self
            .connection
            .translate_coordinates(top.root, window, x, y)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
        {
            drag.at = PhysicalPoint::new(i32::from(at.dst_x), i32::from(at.dst_y));
        }
        if let Some(pointer) = self
            .connection
            .query_pointer(top.root)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
        {
            drag.modifiers = self.modifiers(u16::from(pointer.mask));
        }
    }

    /// Asks the source for the next thing wanted, or tells the window of
    /// the drag when there is nothing left to ask for.
    fn ask_next(&self, inner: &Inner, top: &TopLevel, drag: &mut Drag, time: u32) {
        let Some(window) = self.id() else { return };
        let atoms = &top.clipboard.atoms;
        while let Some((kind, target)) = drag.wanted.pop_front() {
            let property = atoms.XdndSelection;
            let limit = match kind {
                Kind::Files => URI_LIST_BYTES,
                Kind::Text => TEXT_BYTES,
            };
            // Nothing an earlier drag left may pass for this one's.
            let _ = self.connection.delete_property(window, property);
            let asked = self
                .connection
                .convert_selection(window, atoms.XdndSelection, target, property, time)
                .is_ok();
            if asked {
                drag.asked_at = time;
                let incoming = Incoming::new(window, property, atoms.INCR, limit);
                drag.asking = Some((kind, target, incoming));
                let _ = self.connection.flush();
                return;
            }
        }
        self.arrived(inner, drag);
        if drag.owes_status {
            drag.owes_status = false;
            self.send_status(top, drag);
        }
    }

    /// All the data has come: the window is told of the drag.
    fn arrived(&self, inner: &Inner, drag: &mut Drag) {
        drag.told = true;
        let answer = inner.drag(RawDrag::Enter {
            at: drag.at,
            data: std::mem::take(&mut drag.data),
            modifiers: drag.modifiers,
        });
        drag.taken = answer == Handled::Yes;
    }

    /// The source answered a request for the drag's data.
    pub(super) fn drag_answered(
        &self,
        inner: &Inner,
        top: &TopLevel,
        notify: &SelectionNotifyEvent,
    ) {
        if notify.selection != top.clipboard.atoms.XdndSelection {
            return;
        }
        // An answer to a request of an earlier drag, late, is not this
        // drag's: it carries the time of its own request back. A request
        // made at `CurrentTime` (0) may be answered with the server's.
        let asked = |drag: &Drag| {
            let time = drag.asked_at == 0 || drag.asked_at == notify.time;
            time && drag
                .asking
                .as_ref()
                .is_some_and(|(_, target, _)| *target == notify.target)
        };
        let Some(mut drag) = self.take_drag(top, asked) else {
            return;
        };
        let Some((_, _, incoming)) = &mut drag.asking else {
            return;
        };
        let step = incoming.answered(&self.connection, notify.property);
        self.drag_step(inner, top, drag, step, notify.time);
    }

    /// A property of the window changed: perhaps a piece of the data.
    pub(super) fn drag_piece(&self, inner: &Inner, top: &TopLevel, event: &PropertyNotifyEvent) {
        let Some(mut drag) = self.take_drag(top, |drag| drag.asking.is_some()) else {
            return;
        };
        let Some((_, _, incoming)) = &mut drag.asking else {
            return;
        };
        let step = incoming.changed(&self.connection, event);
        self.drag_step(inner, top, drag, step, event.time);
    }

    fn drag_step(&self, inner: &Inner, top: &TopLevel, mut drag: Drag, step: Step, time: u32) {
        if let Step::Done(data) = step {
            let Some((kind, _, _)) = drag.asking.take() else {
                return;
            };
            if let Some(data) = data {
                self.store(&mut drag.data, kind, &data);
            }
            self.ask_next(inner, top, &mut drag, time);
        }
        if drag.told && drag.dropped {
            self.dropped(inner, top, drag);
        } else {
            self.keep_drag(inner, top, drag);
        }
    }

    fn store(&self, dragged: &mut DragData, kind: Kind, data: &Data) {
        match kind {
            Kind::Files => {
                let host = rustix::system::uname();
                dragged.files = files(&data.bytes, host.nodename().to_bytes());
            }
            Kind::Text => {
                let text = if data.type_ == u32::from(AtomEnum::STRING) {
                    selection::latin1_text(&data.bytes)
                } else {
                    selection::utf8_text(&data.bytes)
                };
                dragged.text = Some(text);
            }
        }
    }

    /// The drag was dropped, and the window knows of it.
    fn dropped(&self, inner: &Inner, top: &TopLevel, drag: Drag) {
        // A window that refused the drag hears it leave, whatever the
        // source says.
        let answer = if drag.taken {
            inner.drag(RawDrag::Drop {
                at: drag.at,
                modifiers: drag.modifiers,
            })
        } else {
            inner.drag(RawDrag::Leave)
        };
        self.send_finished(top, &drag, drag.taken && answer == Handled::Yes);
        self.forget(&drag);
    }

    /// The drag left the window, or its source is gone.
    fn drag_left(&self, inner: &Inner, top: &TopLevel, drag: Drag) {
        if drag.told {
            inner.drag(RawDrag::Leave);
        }
        self.abandon(top, &drag);
    }

    /// The drag ends with no answer from the window: a source that dropped
    /// it is told that nothing was taken, and no longer listened to.
    fn abandon(&self, top: &TopLevel, drag: &Drag) {
        if drag.dropped {
            self.send_finished(top, drag, false);
        }
        self.forget(drag);
    }

    /// The window is being disabled for a file dialog: a drag over it ends
    /// as if it had left, refused. The handler hears it leave if it heard it
    /// come; a source that dropped is told nothing was taken, one still
    /// dragging that the window takes nothing, and neither is listened to
    /// any more, so no answer to a request for its data reaches the
    /// handler while the dialog is open.
    pub(super) fn cancel_drag(&self, inner: &Inner, top: &TopLevel) {
        let Some(mut drag) = self.take_drag(top, |_| true) else {
            return;
        };
        drag.taken = false;
        if !drag.dropped {
            self.send_status(top, &drag);
        }
        self.drag_left(inner, top, drag);
    }

    /// A drag from `source` that has come over the window, been told to the
    /// handler if `told`, and been dropped if `dropped`, as a test sets one
    /// up without a program to drag from.
    #[cfg(test)]
    pub(super) fn fake_drag(&self, top: &TopLevel, source: u32, told: bool, dropped: bool) {
        let window = self.id().expect("open");
        *top.drag.borrow_mut() = Some(Drag {
            source,
            window,
            wanted: VecDeque::new(),
            asking: None,
            asked_at: 0,
            data: DragData::files(["/tmp/dragged.wav"]),
            asked: true,
            told,
            at: PhysicalPoint::new(1, 1),
            modifiers: Modifiers::NONE,
            link: false,
            owes_status: false,
            dropped,
            taken: told,
        });
    }

    /// Whether a drag is over the window, for tests.
    #[cfg(test)]
    pub(super) fn has_drag(&self, top: &TopLevel) -> bool {
        top.drag.borrow().is_some()
    }

    /// The window `gone` was destroyed: if it is the drag's source, the
    /// drag is over.
    pub(super) fn drag_source_gone(&self, inner: &Inner, top: &TopLevel, gone: u32) {
        if let Some(drag) = self.take_drag(top, |drag| drag.source == gone) {
            if drag.told {
                inner.drag(RawDrag::Leave);
            }
        }
    }

    /// Takes the drag out while it is handled, so that nothing is borrowed
    /// when the window's handler runs.
    fn take_drag(&self, top: &TopLevel, wanted: impl FnOnce(&Drag) -> bool) -> Option<Drag> {
        let mut drag = top.drag.borrow_mut();
        if drag.as_ref().is_some_and(wanted) {
            drag.take()
        } else {
            None
        }
    }

    fn keep_drag(&self, inner: &Inner, top: &TopLevel, drag: Drag) {
        // The handler may have closed the window.
        if inner.is_open() {
            *top.drag.borrow_mut() = Some(drag);
        } else {
            self.abandon(top, &drag);
        }
    }

    /// Stops listening to the source.
    fn forget(&self, drag: &Drag) {
        let none = ChangeWindowAttributesAux::new().event_mask(EventMask::NO_EVENT);
        let _ = self.connection.change_window_attributes(drag.source, &none);
        let _ = self.connection.flush();
    }

    /// The action the window takes: a copy, or a link when that is what the
    /// source offers. Never a move, which would have the source delete what
    /// it gave.
    fn action(top: &TopLevel, drag: &Drag, taken: bool) -> Atom {
        let atoms = &top.clipboard.atoms;
        match (taken, drag.link) {
            (false, _) => NONE,
            (true, false) => atoms.XdndActionCopy,
            (true, true) => atoms.XdndActionLink,
        }
    }

    fn send_status(&self, top: &TopLevel, drag: &Drag) {
        let window = drag.window;
        // The second flag asks for positions wherever the pointer goes, as
        // the answer may differ from one pixel to the next.
        let flags = u32::from(drag.taken) | 2;
        let action = Self::action(top, drag, drag.taken);
        let data = [window, flags, 0, 0, action];
        self.tell_source(drag, top.clipboard.atoms.XdndStatus, data);
    }

    fn send_finished(&self, top: &TopLevel, drag: &Drag, accepted: bool) {
        let window = drag.window;
        let action = Self::action(top, drag, accepted);
        let data = [window, u32::from(accepted), action, 0, 0];
        self.tell_source(drag, top.clipboard.atoms.XdndFinished, data);
    }

    fn tell_source(&self, drag: &Drag, type_: Atom, data: [u32; 5]) {
        let message = ClientMessageEvent::new(32, drag.source, type_, data);
        let _ = self
            .connection
            .send_event(false, drag.source, EventMask::NO_EVENT, message);
        let _ = self.connection.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(list: &[u8]) -> Vec<PathBuf> {
        files(list, b"organ")
    }

    #[test]
    fn a_list_of_uris_gives_the_files_of_this_machine() {
        let list = b"# from a file manager\r\n\
            file:///home/a/kick%20drum.wav\r\n\
            file://localhost/tmp/snare.wav\r\n\
            FILE://Organ/tmp/hat.wav\r\n\
            file:/tmp/clap.wav\r\n\
            file://elsewhere/tmp/theirs.wav\r\n\
            http://example.com/tom.wav\r\n\
            file:relative.wav\r\n\
            file://localhost\r\n\
            \r\n\
            file\r\n\
            file:///tmp/%00.wav\r\n";
        let expected = [
            "/home/a/kick drum.wav",
            "/tmp/snare.wav",
            "/tmp/hat.wav",
            "/tmp/clap.wav",
        ];
        assert_eq!(paths(list), expected.map(PathBuf::from));
        // Lines may end with a line feed alone, and the last with nothing.
        assert_eq!(
            paths(b"file:///a\nfile:///b\0"),
            ["/a", "/b"].map(PathBuf::from)
        );
        assert_eq!(paths(b""), [] as [PathBuf; 0]);
    }

    #[test]
    fn escapes_are_bytes_and_anything_else_stays() {
        // UTF-8, and a name that is not UTF-8, as Linux allows.
        assert_eq!(paths(b"file:///%C3%93rg%c3%a3o"), [PathBuf::from("/Órgão")]);
        assert_eq!(
            paths(b"file:///%FF"),
            [PathBuf::from(OsString::from_vec(b"/\xFF".to_vec()))]
        );
        assert_eq!(unescape(b"100%"), b"100%");
        assert_eq!(unescape(b"%2"), b"%2");
        assert_eq!(unescape(b"%zz%41%"), b"%zzA%");
        assert_eq!(unescape(b"%%41"), b"%A");
        assert_eq!(unescape(b"%23a#b"), b"#a#b");
    }

    #[test]
    fn a_huge_list_gives_the_first_files() {
        let list = "file:///a\r\n".repeat(MAX_DRAGGED_FILES + 5);
        assert_eq!(paths(list.as_bytes()).len(), MAX_DRAGGED_FILES);
    }
}
