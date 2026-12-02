//! Data that comes from another program through a selection (ICCCM): the
//! clipboard's, and a drag's. The owner writes it to a property of one of
//! our windows, whole or, when it is large, a piece at a time (`INCR`). The
//! text in it is decoded here too.

use x11rb::NONE;
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{Atom, AtomEnum, ConnectionExt as _, Property, PropertyNotifyEvent};

use super::connect::Connection;
use crate::clipboard::MAX_CLIPBOARD_UNITS;

/// The most bytes of text read from another program: enough for
/// [`MAX_CLIPBOARD_UNITS`] UTF-16 units of UTF-8, which has at most three
/// bytes to a unit.
pub(super) const TEXT_BYTES: usize = MAX_CLIPBOARD_UNITS * 4;

/// What came to a property.
pub(super) struct Data {
    /// What the owner says it is.
    pub(super) type_: Atom,
    /// At most the limit asked for; what is beyond it is not kept.
    pub(super) bytes: Vec<u8>,
}

/// Where a transfer is.
pub(super) enum Step {
    /// More is to come.
    Waiting,
    /// All of it came, or the owner refused (`None`).
    Done(Option<Data>),
}

/// Data on its way to `property` of `window`. The window must have
/// selected `PropertyChange` before the data was asked for.
pub(super) struct Incoming {
    window: u32,
    property: Atom,
    incr: Atom,
    limit: usize,
    /// The pieces so far, once the owner said it sends them one at a time.
    pieces: Option<Data>,
}

impl Incoming {
    /// A transfer of at most `limit` bytes, with `incr` the `INCR` atom.
    pub(super) fn new(window: u32, property: Atom, incr: Atom, limit: usize) -> Incoming {
        Incoming {
            window,
            property,
            incr,
            limit,
            pieces: None,
        }
    }

    /// The owner answered the request with a `SelectionNotify` naming
    /// `property`, or none if it refused.
    pub(super) fn answered(&mut self, connection: &Connection, property: Atom) -> Step {
        if property == NONE {
            return Step::Done(None);
        }
        match self.take(connection) {
            Some(data) if data.type_ == self.incr => {
                // Deleting the property, as `take` did, asks for the first
                // piece.
                self.pieces = Some(Data {
                    type_: NONE,
                    bytes: Vec::new(),
                });
                Step::Waiting
            }
            data => Step::Done(data),
        }
    }

    /// A property of one of our windows changed: while the owner sends
    /// pieces, each new value of ours is one, and an empty one the end.
    pub(super) fn changed(&mut self, connection: &Connection, event: &PropertyNotifyEvent) -> Step {
        if self.pieces.is_none()
            || event.window != self.window
            || event.atom != self.property
            || event.state != Property::NEW_VALUE
        {
            return Step::Waiting;
        }
        let Some(piece) = self.take(connection) else {
            return Step::Waiting;
        };
        if piece.bytes.is_empty() {
            return Step::Done(self.pieces.take());
        }
        let limit = self.limit;
        if let Some(pieces) = &mut self.pieces {
            pieces.type_ = piece.type_;
            let room = limit.saturating_sub(pieces.bytes.len());
            let kept = room.min(piece.bytes.len());
            pieces.bytes.extend_from_slice(&piece.bytes[..kept]);
        }
        Step::Waiting
    }

    /// The property's value, which is then deleted; `None` if there is
    /// none.
    fn take(&self, connection: &Connection) -> Option<Data> {
        let words = u32::try_from(self.limit / 4 + 1).unwrap_or(u32::MAX);
        let reply = connection
            .get_property(false, self.window, self.property, AtomEnum::ANY, 0, words)
            .ok()?
            .reply()
            .ok()?;
        if reply.type_ == NONE {
            return None;
        }
        let _ = connection.delete_property(self.window, self.property);
        let _ = connection.flush();
        let mut bytes = reply.value;
        bytes.truncate(self.limit);
        Some(Data {
            type_: reply.type_,
            bytes,
        })
    }
}

/// `text` up to its first NUL and at most [`MAX_CLIPBOARD_UNITS`] UTF-16
/// units, with no character cut in two.
pub(super) fn limit_text(text: &str) -> String {
    let text = text.split('\0').next().unwrap_or_default();
    let mut units = 0;
    text.chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= MAX_CLIPBOARD_UNITS
        })
        .collect()
}

/// UTF-8 bytes as text, within the limits of [`limit_text`], with what is
/// not valid UTF-8 replaced by U+FFFD.
pub(super) fn utf8_text(bytes: &[u8]) -> String {
    limit_text(&String::from_utf8_lossy(bytes))
}

/// Latin-1 bytes, which the `STRING` type holds, as text.
pub(super) fn latin1_text(bytes: &[u8]) -> String {
    let text: String = bytes.iter().map(|&byte| char::from(byte)).collect();
    limit_text(&text)
}

/// `text` in Latin-1, with a question mark for each character it lacks.
pub(super) fn to_latin1(text: &str) -> Vec<u8> {
    text.chars()
        .map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?'))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_cut_at_a_nul_and_at_the_limit_between_characters() {
        assert_eq!(limit_text("-6 dB\0hidden"), "-6 dB");
        assert_eq!(limit_text(""), "");
        let long = "a".repeat(MAX_CLIPBOARD_UNITS + 10);
        assert_eq!(limit_text(&long).len(), MAX_CLIPBOARD_UNITS);
        // A character of two units that would cross the limit is left out.
        let odd = format!("{}\u{1F600}b", "a".repeat(MAX_CLIPBOARD_UNITS - 1));
        assert_eq!(limit_text(&odd), "a".repeat(MAX_CLIPBOARD_UNITS - 1));
        let even = format!("{}\u{1F600}b", "a".repeat(MAX_CLIPBOARD_UNITS - 2));
        assert!(limit_text(&even).ends_with('\u{1F600}'));
    }

    #[test]
    fn bytes_become_text_in_either_encoding() {
        assert_eq!(utf8_text("Órgão ♪".as_bytes()), "Órgão ♪");
        assert_eq!(utf8_text(b"a\xFFb\0c"), "a\u{FFFD}b");
        assert_eq!(latin1_text(b"\xD3rg\xE3o\0x"), "Órgão");
        assert_eq!(to_latin1("Órgão ♪\u{1F600}"), b"\xD3rg\xE3o ??");
        // The most bytes read hold the most units of any UTF-8.
        let wide = "€".repeat(MAX_CLIPBOARD_UNITS);
        assert!(wide.len() <= TEXT_BYTES);
    }
}
