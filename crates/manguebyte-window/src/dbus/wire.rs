//! D-Bus marshalling: the values a message carries, as bytes.
//!
//! Written from the D-Bus specification ("Message Protocol"): every type
//! has an alignment counted from the first byte of the message, padding is
//! nul bytes, strings carry their length and a nul, an array its length in
//! bytes (without the padding that follows it) and the padding its
//! elements need even when there are none, structs and dictionary entries
//! start on eight bytes, and a variant is a signature and then the value.
//!
//! The decoder is given bytes from another program: it checks every length
//! before it uses it, never panics, and allocates only for what is really
//! there.

use std::fmt;

/// The most bytes of one array, as the specification says (64 MiB).
const MAX_ARRAY: usize = 1 << 26;

/// The deepest nesting of containers, as the specification says.
const MAX_DEPTH: usize = 64;

/// Why bytes are not a valid message, or a value cannot be marshalled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WireError(pub(crate) &'static str);

impl fmt::Display for WireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for WireError {}

type Result<T> = std::result::Result<T, WireError>;

fn fail<T>(why: &'static str) -> Result<T> {
    Err(WireError(why))
}

/// A value of any type D-Bus marshals, except file descriptors, which this
/// client does not pass.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Byte(u8),
    Bool(bool),
    Int16(i16),
    UInt16(u16),
    Int32(i32),
    UInt32(u32),
    Int64(i64),
    UInt64(u64),
    Double(f64),
    Str(String),
    Path(String),
    Signature(String),
    /// An array, with the signature of one element (`"y"`, `"(us)"`).
    Array {
        element: String,
        items: Vec<Value>,
    },
    Struct(Vec<Value>),
    /// A dictionary entry: only ever an array's element.
    Entry(Box<Value>, Box<Value>),
    Variant(Box<Value>),
}

impl Value {
    /// The signature of the value.
    pub(crate) fn signature(&self) -> String {
        match self {
            Value::Byte(_) => "y".into(),
            Value::Bool(_) => "b".into(),
            Value::Int16(_) => "n".into(),
            Value::UInt16(_) => "q".into(),
            Value::Int32(_) => "i".into(),
            Value::UInt32(_) => "u".into(),
            Value::Int64(_) => "x".into(),
            Value::UInt64(_) => "t".into(),
            Value::Double(_) => "d".into(),
            Value::Str(_) => "s".into(),
            Value::Path(_) => "o".into(),
            Value::Signature(_) => "g".into(),
            Value::Array { element, .. } => format!("a{element}"),
            Value::Struct(fields) => {
                let inner: String = fields.iter().map(Value::signature).collect();
                format!("({inner})")
            }
            Value::Entry(key, value) => format!("{{{}{}}}", key.signature(), value.signature()),
            Value::Variant(_) => "v".into(),
        }
    }

    /// A string value.
    pub(crate) fn text(text: impl Into<String>) -> Value {
        Value::Str(text.into())
    }

    /// A variant holding `value`.
    pub(crate) fn variant(value: Value) -> Value {
        Value::Variant(Box::new(value))
    }

    /// An array of dictionary entries from string keys to variants
    /// (`a{sv}`).
    pub(crate) fn vardict(entries: Vec<(String, Value)>) -> Value {
        Value::Array {
            element: "{sv}".into(),
            items: entries
                .into_iter()
                .map(|(key, value)| {
                    Value::Entry(Box::new(Value::Str(key)), Box::new(Value::variant(value)))
                })
                .collect(),
        }
    }

    /// The text of a string or object path.
    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(text) | Value::Path(text) => Some(text),
            _ => None,
        }
    }

    /// The number of an unsigned 32-bit value.
    pub(crate) fn as_u32(&self) -> Option<u32> {
        match self {
            Value::UInt32(number) => Some(*number),
            _ => None,
        }
    }

    /// What a variant holds; any other value is itself.
    pub(crate) fn unwrapped(&self) -> &Value {
        match self {
            Value::Variant(inner) => inner.unwrapped(),
            other => other,
        }
    }

    /// The value under `key` of an `a{sv}` (or any dictionary with string
    /// keys), without its variant.
    pub(crate) fn lookup(&self, key: &str) -> Option<&Value> {
        let Value::Array { items, .. } = self else {
            return None;
        };
        items.iter().find_map(|item| match item {
            Value::Entry(name, value) if name.as_str() == Some(key) => Some(value.unwrapped()),
            _ => None,
        })
    }
}

/// How many bytes a value of the type whose signature starts with `code`
/// is aligned to.
fn alignment(code: u8) -> usize {
    match code {
        b'n' | b'q' => 2,
        b'b' | b'i' | b'u' | b'h' | b's' | b'o' | b'a' => 4,
        b'x' | b't' | b'd' | b'(' | b'{' => 8,
        // Bytes, signatures and variants.
        _ => 1,
    }
}

/// The length of the single complete type at the start of `sig`.
fn type_len(sig: &[u8], arrays: usize, structs: usize) -> Result<usize> {
    let Some(&first) = sig.first() else {
        return fail("a signature ends where a type should be");
    };
    match first {
        b'y' | b'b' | b'n' | b'q' | b'i' | b'u' | b'x' | b't' | b'd' | b's' | b'o' | b'g'
        | b'h' | b'v' => Ok(1),
        b'a' => {
            if arrays >= 32 {
                return fail("arrays nested more than 32 deep");
            }
            Ok(1 + type_len(&sig[1..], arrays + 1, structs)?)
        }
        b'(' => {
            if structs >= 32 {
                return fail("structs nested more than 32 deep");
            }
            let mut at = 1;
            loop {
                match sig.get(at) {
                    Some(b')') if at == 1 => return fail("an empty struct"),
                    Some(b')') => return Ok(at + 1),
                    Some(_) => at += type_len(&sig[at..], arrays, structs + 1)?,
                    None => return fail("a struct that is not closed"),
                }
            }
        }
        b'{' => {
            if structs >= 32 {
                return fail("structs nested more than 32 deep");
            }
            let key = type_len(sig.get(1..).unwrap_or_default(), arrays, structs + 1)?;
            if !matches!(
                sig[1],
                b'y' | b'b' | b'n' | b'q' | b'i' | b'u' | b'x' | b't' | b'd' | b's' | b'o' | b'g'
            ) {
                return fail("a dictionary key that is not a basic type");
            }
            let value = type_len(sig.get(1 + key..).unwrap_or_default(), arrays, structs + 1)?;
            match sig.get(1 + key + value) {
                Some(b'}') => Ok(key + value + 2),
                _ => fail("a dictionary entry that is not closed"),
            }
        }
        _ => fail("a type code the specification does not have"),
    }
}

/// Whether `sig` is one complete type, and only that.
fn is_one_type(sig: &[u8]) -> bool {
    type_len(sig, 0, 0).is_ok_and(|len| len == sig.len())
}

/// Whether `sig` is any number of complete types, as a message's body has.
fn is_signature(sig: &[u8]) -> bool {
    let mut at = 0;
    while at < sig.len() {
        match type_len(&sig[at..], 0, 0) {
            Ok(len) => at += len,
            Err(_) => return false,
        }
    }
    sig.len() <= 255
}

/// Whether `path` is an object path: `/`, or `/` and elements of `[A-Za-z0-9_]`
/// that are not empty, with no trailing `/`.
pub(crate) fn is_object_path(path: &str) -> bool {
    if path == "/" {
        return true;
    }
    path.strip_prefix('/').is_some_and(|rest| {
        rest.split('/')
            .all(|element| !element.is_empty() && element.bytes().all(is_path_byte))
    })
}

fn is_path_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Marshals values into bytes, counting alignment from the first byte
/// written.
pub(crate) struct Writer {
    bytes: Vec<u8>,
    big: bool,
}

impl Writer {
    pub(crate) fn new(big: bool) -> Writer {
        Writer {
            bytes: Vec::new(),
            big,
        }
    }

    pub(crate) fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    pub(crate) fn raw(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }

    pub(crate) fn pad(&mut self, to: usize) {
        while self.bytes.len() % to != 0 {
            self.bytes.push(0);
        }
    }

    fn number<const N: usize>(&mut self, little: [u8; N], big: [u8; N]) {
        self.pad(N);
        self.bytes
            .extend_from_slice(if self.big { &big } else { &little });
    }

    pub(crate) fn u32(&mut self, number: u32) {
        self.number(number.to_le_bytes(), number.to_be_bytes());
    }

    fn string(&mut self, text: &str) -> Result<()> {
        if text.contains('\0') {
            return fail("a string with a nul in it");
        }
        let Ok(len) = u32::try_from(text.len()) else {
            return fail("a string longer than 4 GiB");
        };
        self.u32(len);
        self.bytes.extend_from_slice(text.as_bytes());
        self.bytes.push(0);
        Ok(())
    }

    fn signature(&mut self, sig: &str) -> Result<()> {
        if !is_signature(sig.as_bytes()) {
            return fail("a signature that is not valid");
        }
        // At most 255, as checked above.
        self.bytes.push(sig.len() as u8);
        self.bytes.extend_from_slice(sig.as_bytes());
        self.bytes.push(0);
        Ok(())
    }

    /// Marshals `value`.
    pub(crate) fn value(&mut self, value: &Value) -> Result<()> {
        self.nested(value, 0)
    }

    fn nested(&mut self, value: &Value, depth: usize) -> Result<()> {
        if depth > MAX_DEPTH {
            return fail("containers nested more than 64 deep");
        }
        match value {
            Value::Byte(number) => self.bytes.push(*number),
            Value::Bool(flag) => self.u32(u32::from(*flag)),
            Value::Int16(n) => self.number(n.to_le_bytes(), n.to_be_bytes()),
            Value::UInt16(n) => self.number(n.to_le_bytes(), n.to_be_bytes()),
            Value::Int32(n) => self.number(n.to_le_bytes(), n.to_be_bytes()),
            Value::UInt32(n) => self.number(n.to_le_bytes(), n.to_be_bytes()),
            Value::Int64(n) => self.number(n.to_le_bytes(), n.to_be_bytes()),
            Value::UInt64(n) => self.number(n.to_le_bytes(), n.to_be_bytes()),
            Value::Double(n) => self.number(n.to_le_bytes(), n.to_be_bytes()),
            Value::Str(text) => self.string(text)?,
            Value::Path(path) => {
                if !is_object_path(path) {
                    return fail("an object path that is not valid");
                }
                self.string(path)?;
            }
            Value::Signature(sig) => self.signature(sig)?,
            Value::Array { element, items } => {
                if !is_one_type(element.as_bytes()) {
                    return fail("an array whose element type is not one type");
                }
                self.pad(4);
                let length_at = self.bytes.len();
                self.bytes.extend_from_slice(&[0; 4]);
                self.pad(alignment(element.as_bytes()[0]));
                let start = self.bytes.len();
                for item in items {
                    if item.signature() != *element {
                        return fail("an array element of another type than the array's");
                    }
                    self.nested(item, depth + 1)?;
                }
                let length = self.bytes.len() - start;
                if length > MAX_ARRAY {
                    return fail("an array longer than 64 MiB");
                }
                // At most 2^26, checked above.
                let length = length as u32;
                let field = if self.big {
                    length.to_be_bytes()
                } else {
                    length.to_le_bytes()
                };
                self.bytes[length_at..length_at + 4].copy_from_slice(&field);
            }
            Value::Struct(fields) => {
                if fields.is_empty() {
                    return fail("an empty struct");
                }
                self.pad(8);
                for field in fields {
                    self.nested(field, depth + 1)?;
                }
            }
            Value::Entry(key, value) => {
                self.pad(8);
                self.nested(key, depth + 1)?;
                self.nested(value, depth + 1)?;
            }
            Value::Variant(inner) => {
                self.signature(&inner.signature())?;
                self.nested(inner, depth + 1)?;
            }
        }
        Ok(())
    }
}

/// Reads values from bytes, counting alignment from the first byte of the
/// slice it is given.
pub(crate) struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    big: bool,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(bytes: &'a [u8], at: usize, big: bool) -> Reader<'a> {
        Reader { bytes, at, big }
    }

    /// Where the reader is.
    pub(crate) fn position(&self) -> usize {
        self.at
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let end = self.at.checked_add(count);
        let Some(taken) = end.and_then(|end| self.bytes.get(self.at..end)) else {
            return fail("a message that ends too soon");
        };
        self.at += count;
        Ok(taken)
    }

    pub(crate) fn align(&mut self, to: usize) -> Result<()> {
        let padding = (to - self.at % to) % to;
        if self.take(padding)?.iter().any(|&byte| byte != 0) {
            return fail("padding that is not nul");
        }
        Ok(())
    }

    fn number<const N: usize>(&mut self) -> Result<[u8; N]> {
        self.align(N)?;
        let mut bytes = [0; N];
        bytes.copy_from_slice(self.take(N)?);
        if self.big {
            bytes.reverse();
        }
        // Little-endian order from here on.
        Ok(bytes)
    }

    pub(crate) fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.number()?))
    }

    fn string(&mut self) -> Result<String> {
        let len = self.u32()? as usize;
        let bytes = self.take(len)?;
        if self.take(1)?[0] != 0 {
            return fail("a string that does not end with a nul");
        }
        match std::str::from_utf8(bytes) {
            Ok(text) if !text.contains('\0') => Ok(text.to_owned()),
            _ => fail("a string that is not UTF-8 without nul"),
        }
    }

    fn signature(&mut self) -> Result<String> {
        let len = usize::from(self.take(1)?[0]);
        let bytes = self.take(len)?;
        if self.take(1)?[0] != 0 {
            return fail("a signature that does not end with a nul");
        }
        if !is_signature(bytes) {
            return fail("a signature that is not valid");
        }
        // Valid signatures are ASCII.
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }

    /// Reads one value of the single complete type `sig`.
    pub(crate) fn value(&mut self, sig: &[u8]) -> Result<Value> {
        if !is_one_type(sig) {
            return fail("a signature that is not one complete type");
        }
        self.nested(sig, 0)
    }

    fn nested(&mut self, sig: &[u8], depth: usize) -> Result<Value> {
        if depth > MAX_DEPTH {
            return fail("containers nested more than 64 deep");
        }
        let Some(&code) = sig.first() else {
            return fail("a type that is missing");
        };
        Ok(match code {
            b'y' => Value::Byte(self.take(1)?[0]),
            b'b' => match self.u32()? {
                0 => Value::Bool(false),
                1 => Value::Bool(true),
                _ => return fail("a boolean that is neither 0 nor 1"),
            },
            b'n' => Value::Int16(i16::from_le_bytes(self.number()?)),
            b'q' => Value::UInt16(u16::from_le_bytes(self.number()?)),
            b'i' => Value::Int32(i32::from_le_bytes(self.number()?)),
            b'u' => Value::UInt32(u32::from_le_bytes(self.number()?)),
            b'x' => Value::Int64(i64::from_le_bytes(self.number()?)),
            b't' => Value::UInt64(u64::from_le_bytes(self.number()?)),
            b'd' => Value::Double(f64::from_le_bytes(self.number()?)),
            b's' => Value::Str(self.string()?),
            b'o' => {
                let path = self.string()?;
                if !is_object_path(&path) {
                    return fail("an object path that is not valid");
                }
                Value::Path(path)
            }
            b'g' => Value::Signature(self.signature()?),
            b'h' => return fail("a file descriptor, which this client does not take"),
            b'a' => {
                let length = self.u32()? as usize;
                if length > MAX_ARRAY {
                    return fail("an array longer than 64 MiB");
                }
                let element = &sig[1..];
                self.align(alignment(element[0]))?;
                let Some(end) = self
                    .at
                    .checked_add(length)
                    .filter(|&end| end <= self.bytes.len())
                else {
                    return fail("an array that ends after its message");
                };
                let mut items = Vec::new();
                while self.at < end {
                    items.push(self.nested(element, depth + 1)?);
                }
                if self.at != end {
                    return fail("an array whose elements run past its length");
                }
                Value::Array {
                    element: String::from_utf8_lossy(element).into_owned(),
                    items,
                }
            }
            b'(' => {
                self.align(8)?;
                let mut fields = Vec::new();
                let inner = &sig[1..sig.len() - 1];
                let mut at = 0;
                while at < inner.len() {
                    let len = type_len(&inner[at..], 0, 0)?;
                    fields.push(self.nested(&inner[at..at + len], depth + 1)?);
                    at += len;
                }
                Value::Struct(fields)
            }
            b'{' => {
                self.align(8)?;
                let key_len = type_len(&sig[1..], 0, 0)?;
                let key = self.nested(&sig[1..1 + key_len], depth + 1)?;
                let value = self.nested(&sig[1 + key_len..sig.len() - 1], depth + 1)?;
                Value::Entry(Box::new(key), Box::new(value))
            }
            b'v' => {
                let inner = self.signature()?;
                if !is_one_type(inner.as_bytes()) {
                    return fail("a variant whose signature is not one type");
                }
                Value::Variant(Box::new(self.nested(inner.as_bytes(), depth + 1)?))
            }
            _ => return fail("a type code the specification does not have"),
        })
    }

    /// Reads one value for each complete type in `sig`.
    pub(crate) fn values(&mut self, sig: &str) -> Result<Vec<Value>> {
        let sig = sig.as_bytes();
        if !is_signature(sig) {
            return fail("a signature that is not valid");
        }
        let mut values = Vec::new();
        let mut at = 0;
        while at < sig.len() {
            let len = type_len(&sig[at..], 0, 0)?;
            values.push(self.value(&sig[at..at + len])?);
            at += len;
        }
        Ok(values)
    }

    /// Whether all the bytes were read.
    pub(crate) fn finished(&self) -> bool {
        self.at == self.bytes.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(values: &[Value], big: bool) -> Vec<u8> {
        let mut writer = Writer::new(big);
        for value in values {
            writer.value(value).expect("marshals");
        }
        writer.into_bytes()
    }

    // The specification's example: the strings "foo", "+" and "bar" in
    // little-endian order, starting on an eight-byte boundary.
    const THREE_STRINGS: [u8; 24] = [
        0x03, 0x00, 0x00, 0x00, b'f', b'o', b'o', 0x00, // "foo"
        0x01, 0x00, 0x00, 0x00, b'+', 0x00, // "+"
        0x00, 0x00, // two bytes of padding to a four-byte boundary
        0x03, 0x00, 0x00, 0x00, b'b', b'a', b'r', 0x00, // "bar"
    ];

    // The specification's example: an array of INT64 holding 5, in
    // big-endian order, starting on an eight-byte boundary.
    const INT64_ARRAY_BIG: [u8; 16] = [
        0x00, 0x00, 0x00, 0x08, // the array's length, which leaves out padding
        0x00, 0x00, 0x00, 0x00, // padding to the elements' eight bytes
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05,
    ];

    // The specification's example: a variant holding the 64-bit integer 5
    // (its signature is `t`, an unsigned one), in big-endian order, starting
    // on an eight-byte boundary.
    const UINT64_VARIANT_BIG: [u8; 16] = [
        0x01, b't', 0x00, // the signature "t"
        0x00, 0x00, 0x00, 0x00, 0x00, // five bytes of padding to eight
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05,
    ];

    #[test]
    fn the_specifications_three_strings_are_written_and_read() {
        let strings = [Value::text("foo"), Value::text("+"), Value::text("bar")];
        assert_eq!(written(&strings, false), THREE_STRINGS);
        let mut reader = Reader::new(&THREE_STRINGS, 0, false);
        assert_eq!(reader.values("sss").as_deref(), Ok(&strings[..]));
        assert!(reader.finished());
    }

    #[test]
    fn the_specifications_array_of_int64_is_written_and_read_in_big_endian() {
        let array = Value::Array {
            element: "x".into(),
            items: vec![Value::Int64(5)],
        };
        assert_eq!(written(std::slice::from_ref(&array), true), INT64_ARRAY_BIG);
        let mut reader = Reader::new(&INT64_ARRAY_BIG, 0, true);
        assert_eq!(reader.value(b"ax"), Ok(array.clone()));
        assert!(reader.finished());
        // The same in little-endian order differs only in the numbers.
        let little = written(&[array], false);
        assert_eq!(&little[..4], [8, 0, 0, 0]);
        assert_eq!(&little[8..], [5, 0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn the_specifications_variant_is_written_and_read_in_big_endian() {
        let variant = Value::variant(Value::UInt64(5));
        assert_eq!(
            written(std::slice::from_ref(&variant), true),
            UINT64_VARIANT_BIG
        );
        let mut reader = Reader::new(&UINT64_VARIANT_BIG, 0, true);
        assert_eq!(reader.value(b"v"), Ok(variant));
        assert!(reader.finished());
    }

    #[test]
    fn an_empty_array_still_pads_to_its_elements() {
        let array = |element: &str| Value::Array {
            element: element.into(),
            items: Vec::new(),
        };
        // The length, then the padding to the elements' alignment.
        assert_eq!(written(&[array("y")], false), [0; 4]);
        assert_eq!(written(&[array("u")], false), [0; 4]);
        assert_eq!(written(&[array("x")], false), [0; 8]);
        assert_eq!(written(&[array("(y)")], false), [0; 8]);
        let bytes = written(&[array("x")], false);
        assert_eq!(Reader::new(&bytes, 0, false).value(b"ax"), Ok(array("x")));
    }

    #[test]
    fn structs_and_dictionary_entries_start_on_eight_bytes() {
        let value = Value::Array {
            element: "{su}".into(),
            items: vec![Value::Entry(
                Box::new(Value::text("a")),
                Box::new(Value::UInt32(9)),
            )],
        };
        let bytes = written(&[Value::Byte(1), value.clone()], false);
        let expected: Vec<u8> = vec![
            1, 0, 0, 0, // the byte, and padding to the array's length
            12, 0, 0, 0, // the array's length: the entry, 8 to 20
            1, 0, 0, 0, b'a', 0, // the entry, on an eight-byte boundary: the key
            0, 0, // padding to the value's four
            9, 0, 0, 0, // the value
        ];
        assert_eq!(bytes, expected);
        let mut reader = Reader::new(&bytes, 0, false);
        assert_eq!(reader.values("ya{su}").map(|v| v[1].clone()), Ok(value));
    }

    #[test]
    fn what_is_written_is_read_back_for_every_kind_of_value() {
        let values = vec![
            Value::Byte(255),
            Value::Bool(true),
            Value::Int16(-2),
            Value::UInt16(65535),
            Value::Int32(i32::MIN),
            Value::UInt32(u32::MAX),
            Value::Int64(i64::MIN),
            Value::UInt64(u64::MAX),
            Value::Double(-0.5),
            Value::text("órgão"),
            Value::Path("/org/freedesktop/portal/desktop".into()),
            Value::Signature("a{sv}".into()),
            Value::vardict(vec![
                ("modal".into(), Value::Bool(true)),
                (
                    "filters".into(),
                    Value::Array {
                        element: "(sa(us))".into(),
                        items: vec![Value::Struct(vec![
                            Value::text("Audio"),
                            Value::Array {
                                element: "(us)".into(),
                                items: vec![Value::Struct(vec![
                                    Value::UInt32(0),
                                    Value::text("*.wav"),
                                ])],
                            },
                        ])],
                    },
                ),
            ]),
        ];
        let signature: String = values.iter().map(Value::signature).collect();
        for big in [false, true] {
            let bytes = written(&values, big);
            let mut reader = Reader::new(&bytes, 0, big);
            assert_eq!(reader.values(&signature), Ok(values.clone()));
            assert!(reader.finished());
        }
    }

    #[test]
    fn signatures_are_checked() {
        for good in [
            "",
            "y",
            "a{sv}",
            "(us)",
            "a(sa(us))",
            "ssa{sv}",
            "v",
            "a{s(a{sv})}",
        ] {
            assert!(is_signature(good.as_bytes()), "{good}");
        }
        for bad in [
            "a", "(", "()", "(u", "a{vs}", "a{s}", "a{sv", "z", "u)", "{sv}x}",
        ] {
            assert!(!is_signature(bad.as_bytes()), "{bad}");
        }
        assert!(!is_signature(&[b'y'; 256]));
        assert!(!is_signature(format!("{}y", "a".repeat(33)).as_bytes()));
        assert!(is_signature(format!("{}y", "a".repeat(32)).as_bytes()));
        // A type that is not one, or not valid, is refused by the reader.
        assert!(Reader::new(&[0; 8], 0, false).value(b"a").is_err());
        assert!(Reader::new(&[0; 8], 0, false).value(b"uu").is_err());
    }

    #[test]
    fn object_paths_are_checked() {
        for good in ["/", "/a", "/org/freedesktop/DBus", "/a_1/B2"] {
            assert!(is_object_path(good), "{good}");
        }
        for bad in ["", "a", "//", "/a/", "/a//b", "/a-b", "/ä", "/a b"] {
            assert!(!is_object_path(bad), "{bad}");
        }
    }

    #[test]
    fn bad_input_is_an_error_and_never_a_panic() {
        // A string whose length passes the end of the bytes.
        let long = [0xFF, 0xFF, 0xFF, 0x7F, b'a', 0];
        assert!(Reader::new(&long, 0, false).value(b"s").is_err());
        // A string with no nul, with a nul inside, and not UTF-8.
        assert!(
            Reader::new(&[1, 0, 0, 0, b'a', b'b'], 0, false)
                .value(b"s")
                .is_err()
        );
        assert!(
            Reader::new(&[1, 0, 0, 0, 0, 0], 0, false)
                .value(b"s")
                .is_err()
        );
        assert!(
            Reader::new(&[1, 0, 0, 0, 0xFF, 0], 0, false)
                .value(b"s")
                .is_err()
        );
        // A boolean of 2, padding that is not nul, a file descriptor.
        assert!(Reader::new(&[2, 0, 0, 0], 0, false).value(b"b").is_err());
        assert!(
            Reader::new(&[1, 1, 0, 0, 5, 0, 0, 0], 0, false)
                .values("yu")
                .is_err()
        );
        assert!(Reader::new(&[0, 0, 0, 0], 0, false).value(b"h").is_err());
        // An array longer than its message, one longer than the limit, and
        // elements that run past the length.
        assert!(
            Reader::new(&[8, 0, 0, 0, 0, 0, 0, 0], 0, false)
                .value(b"ay")
                .is_err()
        );
        let huge = (MAX_ARRAY as u32 + 1).to_le_bytes();
        assert!(Reader::new(&huge, 0, false).value(b"ay").is_err());
        assert!(
            Reader::new(&[3, 0, 0, 0, 1, 2, 3, 0], 0, false)
                .value(b"au")
                .is_err()
        );
        // A variant nested without end.
        let mut nested = Vec::new();
        for _ in 0..80 {
            nested.extend_from_slice(&[1, b'v', 0]);
        }
        assert!(Reader::new(&nested, 0, false).value(b"v").is_err());
        // Every prefix of a valid body is an error, not a panic.
        let body = written(
            &[Value::vardict(vec![(
                "uris".into(),
                Value::Array {
                    element: "s".into(),
                    items: vec![Value::text("file:///a")],
                },
            )])],
            false,
        );
        for end in 0..body.len() {
            assert!(
                Reader::new(&body[..end], 0, false).value(b"a{sv}").is_err(),
                "{end}"
            );
        }
        assert!(Reader::new(&body, 0, false).value(b"a{sv}").is_ok());
    }

    #[test]
    fn values_that_cannot_be_marshalled_are_refused() {
        let mut writer = Writer::new(false);
        assert!(writer.value(&Value::text("a\0b")).is_err());
        assert!(writer.value(&Value::Path("not a path".into())).is_err());
        assert!(writer.value(&Value::Signature("(".into())).is_err());
        assert!(writer.value(&Value::Struct(Vec::new())).is_err());
        let mixed = Value::Array {
            element: "u".into(),
            items: vec![Value::Byte(1)],
        };
        assert!(writer.value(&mixed).is_err());
        let mut deep = Value::Byte(1);
        for _ in 0..70 {
            deep = Value::variant(deep);
        }
        assert!(writer.value(&deep).is_err());
    }
}
