//! D-Bus messages: the header, its fields, and the body.
//!
//! A message is a fixed header of 16 bytes (byte order, type, flags, the
//! protocol version, the body's length, the serial and the length of the
//! array of header fields), the fields, padding to eight bytes, and the
//! body, whose types the `SIGNATURE` field names.

use super::wire::{Reader, Value, WireError, Writer, is_object_path};

/// The most bytes of a message this client takes or sends. The
/// specification allows 128 MiB; nothing the portal says is near this.
pub(crate) const MAX_MESSAGE: usize = 16 << 20;

/// The flag that says a method call needs no reply.
pub(crate) const NO_REPLY_EXPECTED: u8 = 0x1;

/// What a message is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    MethodCall,
    MethodReturn,
    Error,
    Signal,
}

impl Kind {
    fn code(self) -> u8 {
        match self {
            Kind::MethodCall => 1,
            Kind::MethodReturn => 2,
            Kind::Error => 3,
            Kind::Signal => 4,
        }
    }

    fn from_code(code: u8) -> Option<Kind> {
        match code {
            1 => Some(Kind::MethodCall),
            2 => Some(Kind::MethodReturn),
            3 => Some(Kind::Error),
            4 => Some(Kind::Signal),
            _ => None,
        }
    }
}

/// A message, as the header and the body say it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Message {
    pub(crate) kind: Kind,
    pub(crate) flags: u8,
    pub(crate) serial: u32,
    pub(crate) path: Option<String>,
    pub(crate) interface: Option<String>,
    pub(crate) member: Option<String>,
    pub(crate) error_name: Option<String>,
    pub(crate) reply_serial: Option<u32>,
    pub(crate) destination: Option<String>,
    pub(crate) sender: Option<String>,
    pub(crate) body: Vec<Value>,
}

type Result<T> = std::result::Result<T, WireError>;

/// The header field codes.
const PATH: u8 = 1;
const INTERFACE: u8 = 2;
const MEMBER: u8 = 3;
const ERROR_NAME: u8 = 4;
const REPLY_SERIAL: u8 = 5;
const DESTINATION: u8 = 6;
const SENDER: u8 = 7;
const SIGNATURE: u8 = 8;
const UNIX_FDS: u8 = 9;

impl Message {
    pub(crate) fn blank(kind: Kind, serial: u32) -> Message {
        Message {
            kind,
            flags: 0,
            serial,
            path: None,
            interface: None,
            member: None,
            error_name: None,
            reply_serial: None,
            destination: None,
            sender: None,
            body: Vec::new(),
        }
    }

    /// A method call.
    pub(crate) fn call(
        serial: u32,
        destination: &str,
        path: &str,
        interface: &str,
        member: &str,
        body: Vec<Value>,
    ) -> Message {
        Message {
            destination: Some(destination.into()),
            path: Some(path.into()),
            interface: Some(interface.into()),
            member: Some(member.into()),
            body,
            ..Message::blank(Kind::MethodCall, serial)
        }
    }

    /// Whether this is the signal `member` of `interface`.
    pub(crate) fn is_signal(&self, interface: &str, member: &str) -> bool {
        self.kind == Kind::Signal
            && self.interface.as_deref() == Some(interface)
            && self.member.as_deref() == Some(member)
    }

    /// The message as bytes, in the byte order asked for.
    pub(crate) fn encode(&self, big: bool) -> Result<Vec<u8>> {
        let mut body = Writer::new(big);
        for value in &self.body {
            body.value(value)?;
        }
        let signature: String = self.body.iter().map(Value::signature).collect();
        let body = body.into_bytes();

        let mut fields = Vec::new();
        let mut field = |code: u8, value: Value| {
            fields.push(Value::Struct(vec![
                Value::Byte(code),
                Value::variant(value),
            ]));
        };
        if let Some(path) = &self.path {
            field(PATH, Value::Path(path.clone()));
        }
        if let Some(interface) = &self.interface {
            field(INTERFACE, Value::Str(interface.clone()));
        }
        if let Some(member) = &self.member {
            field(MEMBER, Value::Str(member.clone()));
        }
        if let Some(name) = &self.error_name {
            field(ERROR_NAME, Value::Str(name.clone()));
        }
        if let Some(serial) = self.reply_serial {
            field(REPLY_SERIAL, Value::UInt32(serial));
        }
        if let Some(destination) = &self.destination {
            field(DESTINATION, Value::Str(destination.clone()));
        }
        if let Some(sender) = &self.sender {
            field(SENDER, Value::Str(sender.clone()));
        }
        if !signature.is_empty() {
            field(SIGNATURE, Value::Signature(signature));
        }
        let Ok(body_len) = u32::try_from(body.len()) else {
            return Err(WireError("a body longer than 4 GiB"));
        };

        let mut header = Writer::new(big);
        header.raw(&[
            if big { b'B' } else { b'l' },
            self.kind.code(),
            self.flags,
            1,
        ]);
        header.u32(body_len);
        header.u32(self.serial);
        header.value(&Value::Array {
            element: "(yv)".into(),
            items: fields,
        })?;
        header.pad(8);
        let mut bytes = header.into_bytes();
        bytes.extend_from_slice(&body);
        if bytes.len() > MAX_MESSAGE {
            return Err(WireError("a message longer than this client sends"));
        }
        Ok(bytes)
    }

    /// The length of the message that starts `prefix`, once its first 16
    /// bytes are in: `None` while they are not.
    pub(crate) fn frame_len(prefix: &[u8]) -> Result<Option<usize>> {
        let Some(fixed) = prefix.get(..16) else {
            return Ok(None);
        };
        let big = match fixed[0] {
            b'l' => false,
            b'B' => true,
            _ => return Err(WireError("a message that starts with no byte order")),
        };
        let number = |at: usize| {
            let bytes = [fixed[at], fixed[at + 1], fixed[at + 2], fixed[at + 3]];
            if big {
                u32::from_be_bytes(bytes)
            } else {
                u32::from_le_bytes(bytes)
            }
        } as usize;
        let (body, fields) = (number(4), number(12));
        // 16 is aligned to 8; the fields are padded to 8 after.
        let header = 16usize
            .checked_add(fields)
            .and_then(|end| end.checked_add(7))
            .map(|end| end & !7);
        let total = header.and_then(|header| header.checked_add(body));
        match total {
            Some(total) if total <= MAX_MESSAGE => Ok(Some(total)),
            _ => Err(WireError("a message longer than this client takes")),
        }
    }

    /// Reads the message in `bytes`, which are exactly one message.
    pub(crate) fn decode(bytes: &[u8]) -> Result<Message> {
        if Message::frame_len(bytes)? != Some(bytes.len()) {
            return Err(WireError("bytes that are not exactly one message"));
        }
        let big = bytes[0] == b'B';
        let Some(kind) = Kind::from_code(bytes[1]) else {
            return Err(WireError("a message of a type this client does not know"));
        };
        if bytes[3] != 1 {
            return Err(WireError("a message of another protocol version"));
        }
        let mut reader = Reader::new(bytes, 4, big);
        let _body_len = reader.u32()?;
        let serial = reader.u32()?;
        if serial == 0 {
            return Err(WireError("a message whose serial is 0"));
        }
        let fields = reader.value(b"a(yv)")?;
        reader.align(8)?;
        let body_at = reader.position();

        let mut message = Message {
            flags: bytes[2],
            ..Message::blank(kind, serial)
        };
        let mut signature = String::new();
        let Value::Array { items, .. } = fields else {
            return Err(WireError("header fields that are not an array"));
        };
        for item in items {
            let Value::Struct(parts) = item else {
                return Err(WireError("a header field that is not a struct"));
            };
            let [Value::Byte(code), Value::Variant(value)] = &parts[..] else {
                return Err(WireError("a header field that is not a byte and a variant"));
            };
            let wrong = || WireError("a header field of the wrong type");
            let text = |value: &Value| match value {
                Value::Str(text) => Ok(text.clone()),
                _ => Err(wrong()),
            };
            match *code {
                PATH => match &**value {
                    Value::Path(path) if is_object_path(path) => message.path = Some(path.clone()),
                    _ => return Err(wrong()),
                },
                INTERFACE => message.interface = Some(text(value)?),
                MEMBER => message.member = Some(text(value)?),
                ERROR_NAME => message.error_name = Some(text(value)?),
                REPLY_SERIAL => message.reply_serial = Some(value.as_u32().ok_or_else(wrong)?),
                DESTINATION => message.destination = Some(text(value)?),
                SENDER => message.sender = Some(text(value)?),
                SIGNATURE => match &**value {
                    Value::Signature(sig) => signature.clone_from(sig),
                    _ => return Err(wrong()),
                },
                UNIX_FDS => {
                    if value.as_u32() != Some(0) {
                        return Err(WireError("a message that passes file descriptors"));
                    }
                }
                // Fields this client does not know are skipped.
                _ => {}
            }
        }
        let mut reader = Reader::new(bytes, body_at, big);
        message.body = reader.values(&signature)?;
        if !reader.finished() {
            return Err(WireError("a body longer than its signature says"));
        }
        message.check()?;
        Ok(message)
    }

    /// The fields each kind of message must have.
    fn check(&self) -> Result<()> {
        let needed = match self.kind {
            Kind::MethodCall | Kind::Signal => self.path.is_some() && self.member.is_some(),
            Kind::MethodReturn => self.reply_serial.is_some(),
            Kind::Error => self.reply_serial.is_some() && self.error_name.is_some(),
        };
        let signal = self.kind != Kind::Signal || self.interface.is_some();
        if needed && signal {
            Ok(())
        } else {
            Err(WireError("a message without the fields its type needs"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Hello`, as the specification's rules write it, by hand: the header
    /// (little-endian, a method call, no flags, version 1, no body, serial
    /// 1, 109 bytes of fields), the four fields each on eight bytes, and
    /// the padding to eight.
    fn hello() -> Vec<u8> {
        let mut bytes = vec![b'l', 1, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 109, 0, 0, 0];
        // PATH, a variant of type "o", a string of 21 bytes.
        bytes.extend([1, 1, b'o', 0, 21, 0, 0, 0]);
        bytes.extend(b"/org/freedesktop/DBus\0");
        bytes.extend([0, 0]);
        // INTERFACE, "s", 20 bytes.
        bytes.extend([2, 1, b's', 0, 20, 0, 0, 0]);
        bytes.extend(b"org.freedesktop.DBus\0");
        bytes.extend([0, 0, 0]);
        // MEMBER, "s", 5 bytes.
        bytes.extend([3, 1, b's', 0, 5, 0, 0, 0]);
        bytes.extend(b"Hello\0");
        bytes.extend([0, 0]);
        // DESTINATION, "s", 20 bytes.
        bytes.extend([6, 1, b's', 0, 20, 0, 0, 0]);
        bytes.extend(b"org.freedesktop.DBus\0");
        // The fields end at 125: padding to 128.
        bytes.extend([0, 0, 0]);
        bytes
    }

    fn hello_message() -> Message {
        Message::call(
            1,
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "Hello",
            Vec::new(),
        )
    }

    #[test]
    fn hello_is_the_bytes_the_rules_give() {
        let expected = hello();
        assert_eq!(expected.len(), 128);
        assert_eq!(hello_message().encode(false), Ok(expected.clone()));
        assert_eq!(Message::frame_len(&expected), Ok(Some(128)));
        assert_eq!(Message::decode(&expected), Ok(hello_message()));
    }

    #[test]
    fn a_big_endian_message_reads_as_the_same_message() {
        let message = Message::call(
            7,
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.DBus.Properties",
            "Get",
            vec![
                Value::text("org.freedesktop.portal.FileChooser"),
                Value::text("version"),
            ],
        );
        let little = message.encode(false).expect("encodes");
        let big = message.encode(true).expect("encodes");
        assert_ne!(little, big);
        assert_eq!(big[0], b'B');
        assert_eq!(Message::decode(&little), Ok(message.clone()));
        assert_eq!(Message::decode(&big), Ok(message));
    }

    #[test]
    fn replies_errors_and_signals_carry_their_fields() {
        let reply = Message {
            reply_serial: Some(3),
            sender: Some(":1.9".into()),
            destination: Some(":1.42".into()),
            body: vec![Value::Path("/org/freedesktop/portal/desktop/request/1_42/t".into())],
            ..Message::blank(Kind::MethodReturn, 12)
        };
        let error = Message {
            reply_serial: Some(3),
            error_name: Some("org.freedesktop.DBus.Error.ServiceUnknown".into()),
            body: vec![Value::text("The name is not activatable")],
            ..Message::blank(Kind::Error, 13)
        };
        let signal = Message {
            path: Some("/org/freedesktop/DBus".into()),
            interface: Some("org.freedesktop.DBus".into()),
            member: Some("NameOwnerChanged".into()),
            body: vec![Value::text("a"), Value::text(""), Value::text(":1.1")],
            ..Message::blank(Kind::Signal, 14)
        };
        for message in [reply, error, signal] {
            for big in [false, true] {
                let bytes = message.encode(big).expect("encodes");
                assert_eq!(Message::decode(&bytes), Ok(message.clone()));
            }
        }
        assert!(
            Message {
                member: Some("NameOwnerChanged".into()),
                interface: Some("org.freedesktop.DBus".into()),
                ..Message::blank(Kind::Signal, 1)
            }
            .is_signal("org.freedesktop.DBus", "NameOwnerChanged")
        );
    }

    #[test]
    fn unknown_fields_are_skipped_and_the_rest_is_checked() {
        // A field with code 42 the client does not know.
        let mut known = Message::blank(Kind::Signal, 5);
        known.path = Some("/a".into());
        known.interface = Some("a.b".into());
        known.member = Some("M".into());
        let plain = known.encode(false).expect("encodes");
        // Add the field by hand: grow the array's length, put the field
        // after the others, redo the padding.
        let len = u32::from_le_bytes([plain[12], plain[13], plain[14], plain[15]]) as usize;
        let mut fields = plain[16..16 + len].to_vec();
        while fields.len() % 8 != 0 {
            fields.push(0);
        }
        fields.extend([42, 1, b'y', 0, 9]);
        let mut bytes = plain[..12].to_vec();
        bytes.extend((fields.len() as u32).to_le_bytes());
        bytes.extend(&fields);
        while bytes.len() % 8 != 0 {
            bytes.push(0);
        }
        assert_eq!(Message::decode(&bytes), Ok(known.clone()));
        // A signal with no interface, a serial of 0, another version, an
        // unknown type, and a message that is cut or has bytes after it.
        let mut no_interface = known.clone();
        no_interface.interface = None;
        assert!(Message::decode(&no_interface.encode(false).expect("encodes")).is_err());
        let mut zero = plain.clone();
        zero[8..12].fill(0);
        assert!(Message::decode(&zero).is_err());
        let mut version = plain.clone();
        version[3] = 2;
        assert!(Message::decode(&version).is_err());
        let mut kind = plain.clone();
        kind[1] = 9;
        assert!(Message::decode(&kind).is_err());
        let mut order = plain.clone();
        order[0] = b'x';
        assert!(Message::decode(&order).is_err());
        assert!(Message::frame_len(&order).is_err());
        for end in 0..plain.len() {
            assert!(Message::decode(&plain[..end]).is_err(), "{end}");
        }
        let mut longer = plain.clone();
        longer.push(0);
        assert!(Message::decode(&longer).is_err());
    }

    #[test]
    fn a_length_the_client_does_not_take_is_refused_before_it_is_read() {
        let mut bytes = hello();
        // A body of 2^31 bytes.
        bytes[4..8].copy_from_slice(&0x8000_0000u32.to_le_bytes());
        assert!(Message::frame_len(&bytes).is_err());
        // Fields of 4 GiB less one.
        let mut bytes = hello();
        bytes[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Message::frame_len(&bytes).is_err());
        // Fewer than 16 bytes are not yet a frame.
        assert_eq!(Message::frame_len(&hello()[..15]), Ok(None));
    }
}
