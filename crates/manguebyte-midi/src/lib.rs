//! MIDI: messages, byte streams, files, packets and the state that follows
//! from them.
//!
//! MIDI 1.0:
//!
//! - [`MidiMessage`]: a parsed channel voice message.
//! - [`SystemMessage`]: clock, transport and the other system messages.
//! - [`StreamParser`]: decodes a raw byte stream, with running status,
//!   interleaved real-time bytes and system exclusive data.
//! - [`MidiBuffer`]: messages ordered by their position inside an audio block.
//! - [`mod@file`]: reading and writing standard MIDI files.
//! - [`mod@rpn`]: registered and non-registered parameter numbers, read
//!   from and written as controller sequences.
//! - [`mod@mpe`]: MIDI Polyphonic Expression. Zones, the channel allocator
//!   a sender needs and the note tracker a receiver needs.
//! - [`mod@keyboard`]: which keys are down, with the sustain pedal, in a
//!   form a user interface can read while the audio thread writes it; and
//!   the keys played on an on-screen keyboard, in a form the audio thread
//!   reads as notes while the interface writes it.
//!
//! MIDI 2.0:
//!
//! - [`mod@ump`]: the Universal MIDI Packet and every message it carries.
//! - [`mod@translate`]: conversion between the two protocols, as the
//!   specification prescribes it.
//! - [`mod@ci`]: MIDI Capability Inquiry. Discovery, profiles, property
//!   exchange and process inquiry, read and written, and a device that
//!   answers and asks on an application's behalf.
//!
//! And for both:
//!
//! - [`note_to_hz`] / [`hz_to_note`]: equal-temperament pitch conversions.
//! - [`MessageList`]: a few messages that belong together, held inline.

#![forbid(unsafe_code)]

mod buffer;
pub mod ci;
pub mod file;
pub mod keyboard;
mod list;
mod message;
pub mod mpe;
pub mod rpn;
mod stream;
pub mod translate;
pub mod ump;

pub use buffer::{MidiBuffer, MidiEvent};
pub use list::MessageList;
pub use message::{MidiMessage, RawMidi};
pub use stream::{StreamEvent, StreamParser, SystemMessage};

/// Frequency in hertz of a MIDI note number, in equal temperament with
/// A4 (note 69) at 440 Hz. Fractional notes are allowed.
#[inline]
pub fn note_to_hz(note: f64) -> f64 {
    440.0 * 2f64.powf((note - 69.0) / 12.0)
}

/// MIDI note number of a frequency in hertz. The inverse of [`note_to_hz`].
#[inline]
pub fn hz_to_note(hz: f64) -> f64 {
    69.0 + 12.0 * (hz / 440.0).log2()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pitch_conversions() {
        assert!((note_to_hz(69.0) - 440.0).abs() < 1e-9);
        assert!((note_to_hz(81.0) - 880.0).abs() < 1e-9);
        assert!((note_to_hz(60.0) - 261.625_565).abs() < 1e-5);
        assert!((hz_to_note(note_to_hz(42.5)) - 42.5).abs() < 1e-9);
    }
}
