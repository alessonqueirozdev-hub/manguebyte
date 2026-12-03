//! A part's tuning as it travels from JavaScript: a small header and, for a
//! Scala scale or an MTS message, the bytes of its text.
//!
//! [`decode`] turns the bytes into a [`manguebyte_dsp::Tuning`], off the
//! audio thread; [`TuningSpec::encode`] writes them, as `js/engine.js` does
//! (`encodeTuning`). The layout is fixed, little endian:
//!
//! | Bytes  | Field | |
//! |--------|-------|-|
//! | 0      | `kind` | 0 the default (12-tone equal temperament, A4 at 440 Hz), 1 equal divisions, 2 a named temperament, 3 a Scala scale, 4 an MTS message |
//! | 1      | `temperament` | kind 2: an index of [`TEMPERAMENTS`] |
//! | 2      | `key` | kind 2: the pitch class of the temperament's root, 0 (C) to 11 |
//! | 3      | `reference_key` | the key that sounds `reference_hz`, kinds 1, 2 and 3 without a keyboard mapping |
//! | 4..8   | `divisions` | `u32`, kind 1: steps to the period; kind 3: the length of the `.scl` text |
//! | 8..12  | `transpose` | `i32`, keys |
//! | 12..16 | `mapping` | `u32`, kind 3: the length of the `.kbm` text, 0 for none |
//! | 16..24 | `period` | `f64`, kind 1: the period in cents (1200 for an octave) |
//! | 24..32 | `reference_hz` | `f64` |
//! | 32..40 | `detune` | `f64`, cents |
//! | 40..   | the `.scl` text then the `.kbm` text (kind 3), or the MTS system-exclusive message (kind 4) |
//!
//! For kind 0 nothing after the first byte is read. A Scala scale with a
//! keyboard mapping takes the reference from the mapping, and the header's
//! is ignored. An MTS message changes the tuning the part has: a note change
//! the pitches of the keys it names, a bulk dump those of every key; the
//! rest of the header is ignored.

use core::fmt;

use manguebyte_dsp::tuning::{
    KeyboardMapping, MtsMessage, ScalaScale, Scale, Temperament, Tuning, TuningSettings,
};

/// The size of the header, in bytes.
pub const HEADER_BYTES: usize = 40;

/// The most bytes a tuning message may have, 64 KiB: a Scala scale, with its
/// mapping, or an MTS message (408 bytes at the most) is far smaller than
/// that, and the limit keeps a hostile one from being parsed at length.
/// Decoding allocates and reads the text, and in a browser it happens in the
/// worklet between two render quanta, as the parse of an SFZ text does, so
/// the limit is what bounds that pause.
pub const MAX_BYTES: usize = 1 << 16;

/// The named temperaments, in the order of the `temperament` byte, by the
/// names `js/engine.js` (`TEMPERAMENTS`) gives them.
pub const TEMPERAMENTS: [&str; 8] = [
    "equal",
    "pythagorean",
    "quarter_comma_meantone",
    "werckmeister_iii",
    "kirnberger_iii",
    "vallotti",
    "young",
    "just",
];

/// The temperament at `index` of [`TEMPERAMENTS`].
fn temperament(index: u8) -> Option<Temperament> {
    Some(match index {
        0 => Temperament::equal(),
        1 => Temperament::pythagorean(),
        2 => Temperament::quarter_comma_meantone(),
        3 => Temperament::werckmeister_iii(),
        4 => Temperament::kirnberger_iii(),
        5 => Temperament::vallotti(),
        6 => Temperament::young(),
        7 => Temperament::just(),
        _ => return None,
    })
}

/// Why a tuning message was refused.
#[derive(Debug, Clone, PartialEq)]
pub enum TuningMessageError {
    /// Shorter than its header, or than the lengths it gives.
    Short,
    /// More than [`MAX_BYTES`].
    TooLarge,
    /// The lengths of a Scala message do not add up to its size.
    Lengths,
    /// The `kind` byte is not one of 0 to 4.
    Kind(u8),
    /// The `temperament` byte is not an index of [`TEMPERAMENTS`].
    Temperament(u8),
    /// The Scala or MTS text is not valid; the text says why.
    Text(String),
    /// The tuning could not be built from the settings; the text says why.
    Build(String),
}

impl fmt::Display for TuningMessageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Short => f.write_str("the tuning message is shorter than it says"),
            Self::TooLarge => write!(f, "the tuning message is over {MAX_BYTES} bytes"),
            Self::Lengths => f.write_str("the lengths of the Scala texts do not fit the message"),
            Self::Kind(kind) => write!(f, "{kind} is not a kind of tuning"),
            Self::Temperament(index) => write!(f, "{index} is not a temperament"),
            Self::Text(text) | Self::Build(text) => f.write_str(text),
        }
    }
}

impl std::error::Error for TuningMessageError {}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn f64_at(bytes: &[u8], at: usize) -> f64 {
    let mut word = [0u8; 8];
    word.copy_from_slice(&bytes[at..at + 8]);
    f64::from_le_bytes(word)
}

/// The tuning `bytes` describe. `current` is the tuning the part has, which
/// an MTS message changes; every other kind makes a tuning of its own.
/// Allocates (the texts), and takes a few hundred `exp2` and `log2`: it is
/// a control call's work, never a render call's. In a browser the worklet
/// does it between two quanta (the audio thread allows that, and
/// [`MAX_BYTES`] bounds what it reads); the Aratu Bridge plugin does it on its
/// server thread and hands the result over.
///
/// # Errors
///
/// A [`TuningMessageError`] says what is wrong with the message.
pub fn decode(bytes: &[u8], current: &Tuning) -> Result<Tuning, TuningMessageError> {
    if bytes.len() > MAX_BYTES {
        return Err(TuningMessageError::TooLarge);
    }
    let Some(&kind) = bytes.first() else {
        return Err(TuningMessageError::Short);
    };
    if kind == 0 {
        return Ok(Tuning::default());
    }
    if bytes.len() < HEADER_BYTES {
        return Err(TuningMessageError::Short);
    }
    let payload = &bytes[HEADER_BYTES..];
    let mut settings = TuningSettings {
        reference_key: bytes[3],
        reference_hz: f64_at(bytes, 24),
        transpose: i32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]),
        detune_cents: f64_at(bytes, 32),
        ..TuningSettings::default()
    };
    match kind {
        1 => {
            settings.scale = Scale::Equal {
                divisions: u32_at(bytes, 4),
                period_cents: f64_at(bytes, 16),
            };
        }
        2 => {
            let Some(temperament) = temperament(bytes[1]) else {
                return Err(TuningMessageError::Temperament(bytes[1]));
            };
            settings.scale = Scale::Temperament {
                temperament,
                key: bytes[2],
            };
        }
        3 => {
            let scl = u32_at(bytes, 4) as usize;
            let kbm = u32_at(bytes, 12) as usize;
            if scl.checked_add(kbm) != Some(payload.len()) {
                return Err(TuningMessageError::Lengths);
            }
            let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
            let scale = ScalaScale::parse(&text(&payload[..scl]))
                .map_err(|error| TuningMessageError::Text(format!(".scl: {error}")))?;
            let mapping = if kbm == 0 {
                None
            } else {
                Some(
                    KeyboardMapping::parse(&text(&payload[scl..]))
                        .map_err(|error| TuningMessageError::Text(format!(".kbm: {error}")))?,
                )
            };
            settings.scale = Scale::Scala { scale, mapping };
        }
        4 => {
            let message = MtsMessage::parse(payload)
                .map_err(|error| TuningMessageError::Text(format!("MTS: {error}")))?;
            return Ok(message.apply(current));
        }
        other => return Err(TuningMessageError::Kind(other)),
    }
    settings
        .build()
        .map_err(|error| TuningMessageError::Build(error.to_string()))
}

/// What a tuning message says, for Rust programs to write one.
#[derive(Debug, Clone, PartialEq)]
pub enum TuningSpec<'a> {
    /// 12-tone equal temperament, A4 at 440 Hz.
    Default,
    /// `divisions` equal steps to a period of `period_cents`.
    Equal {
        /// Steps to the period, at least 1.
        divisions: u32,
        /// 1200 for an octave.
        period_cents: f64,
    },
    /// A named temperament: an index of [`TEMPERAMENTS`], on a root.
    Temperament {
        /// The index.
        temperament: u8,
        /// The pitch class of the root, 0 (C) to 11.
        key: u8,
    },
    /// A Scala scale, as the text of a `.scl` file, with the text of a
    /// `.kbm` file if it has a mapping.
    Scala {
        /// The `.scl` text.
        scl: &'a [u8],
        /// The `.kbm` text, if any.
        kbm: Option<&'a [u8]>,
    },
    /// An MTS system-exclusive message.
    Mts(&'a [u8]),
}

/// The settings every kind but MTS has beside it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reference {
    /// The key that sounds [`hz`](Self::hz).
    pub key: u8,
    /// Its frequency, hertz.
    pub hz: f64,
    /// Keys the keyboard is shifted by.
    pub transpose: i32,
    /// Cents every key is moved by.
    pub detune_cents: f64,
}

impl Default for Reference {
    fn default() -> Self {
        Self {
            key: 69,
            hz: 440.0,
            transpose: 0,
            detune_cents: 0.0,
        }
    }
}

impl TuningSpec<'_> {
    /// The message's bytes, with `reference` in its header.
    pub fn encode(&self, reference: Reference) -> Vec<u8> {
        let mut header = [0u8; HEADER_BYTES];
        let mut payload: Vec<u8> = Vec::new();
        let kind: u8 = match *self {
            Self::Default => 0,
            Self::Equal {
                divisions,
                period_cents,
            } => {
                header[4..8].copy_from_slice(&divisions.to_le_bytes());
                header[16..24].copy_from_slice(&period_cents.to_le_bytes());
                1
            }
            Self::Temperament { temperament, key } => {
                header[1] = temperament;
                header[2] = key;
                2
            }
            Self::Scala { scl, kbm } => {
                header[4..8].copy_from_slice(&(scl.len() as u32).to_le_bytes());
                let kbm = kbm.unwrap_or(&[]);
                header[12..16].copy_from_slice(&(kbm.len() as u32).to_le_bytes());
                payload.extend_from_slice(scl);
                payload.extend_from_slice(kbm);
                3
            }
            Self::Mts(sysex) => {
                payload.extend_from_slice(sysex);
                4
            }
        };
        header[0] = kind;
        header[3] = reference.key;
        header[8..12].copy_from_slice(&reference.transpose.to_le_bytes());
        header[24..32].copy_from_slice(&reference.hz.to_le_bytes());
        header[32..40].copy_from_slice(&reference.detune_cents.to_le_bytes());
        let mut bytes = header.to_vec();
        bytes.extend_from_slice(&payload);
        bytes
    }
}
