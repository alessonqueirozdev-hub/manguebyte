//! What the fuzz targets run, and what the replay test runs again.
//!
//! Each function takes the bytes a fuzzer made up and hands them to one of
//! the framework's parsers, then uses what came out, as a program would:
//! decoders are asked for audio, documents are written back out. The rule
//! for all of them is the one the parsers document: hostile input is an
//! error or is skipped, never a panic, never an unbounded allocation,
//! never a hang. A function that returns has met it for those bytes; one
//! that panics, runs out of memory or does not return has found a bug.
//!
//! They live in a library, apart from `fuzz_targets`, so that the same
//! code runs on stable Rust under `cargo test` (`tests/replay.rs`), over
//! the seeds in `fuzz/seeds` and every input that ever made one of them
//! fail, kept in `fuzz/regressions`.

pub mod seeds;

use std::io::Cursor;

use manguebyte_core::AudioBuffer;
use manguebyte_formats::AudioReader;

/// The most frames a decoder is asked for from one input. A file may be
/// legitimately long, but a fuzzer's input is a few kilobytes, so a decoder
/// that goes on longer than this is making audio up.
const MOST_FRAMES: u64 = 1 << 21;

/// Reads `reader` to its end, or to [`MOST_FRAMES`].
fn drain<R: std::io::Read + std::io::Seek>(mut reader: AudioReader<R>) {
    let channels = reader.num_channels().clamp(1, 64);
    let mut buffer = AudioBuffer::<f32>::new(channels, 4096);
    let mut total = 0_u64;
    while let Ok(frames) = reader.read(&mut buffer) {
        if frames == 0 {
            break;
        }
        total += frames as u64;
        if total >= MOST_FRAMES {
            break;
        }
    }
    // And again from the middle, which is what a player's seek does.
    if reader.seek(total / 2).is_ok() {
        let _ = reader.read(&mut buffer);
    }
    std::hint::black_box(reader.metadata());
}

/// A WAV or RF64 file, read whole.
pub fn wav(data: &[u8]) {
    let _ = manguebyte_formats::wav::read(Cursor::new(data));
}

/// An AIFF or AIFC file, read whole.
pub fn aiff(data: &[u8]) {
    let _ = manguebyte_formats::aiff::read(Cursor::new(data));
}

/// A FLAC file, read whole.
pub fn flac(data: &[u8]) {
    let _ = manguebyte_formats::flac::read(Cursor::new(data));
}

/// An MP1, MP2 or MP3 file, read whole.
pub fn mp3(data: &[u8]) {
    let _ = manguebyte_formats::mp3::read(Cursor::new(data));
}

/// An Ogg Vorbis file, read whole.
pub fn vorbis(data: &[u8]) {
    let _ = manguebyte_formats::vorbis::read(Cursor::new(data));
}

/// An Ogg Opus file, read whole.
pub fn opus(data: &[u8]) {
    let _ = manguebyte_formats::opus::read(Cursor::new(data));
}

/// Any audio file, as a player opens it: the format is found from the
/// first bytes, and the audio is streamed block by block, with a seek.
pub fn audio_reader(data: &[u8]) {
    if let Ok(reader) = AudioReader::new(Cursor::new(data)) {
        drain(reader);
    }
}

/// A peak cache, as written next to a file to draw its waveform.
pub fn thumbnail_cache(data: &[u8]) {
    if let Ok(thumbnail) = manguebyte_formats::thumbnail::Thumbnail::read_cache(data, None) {
        let mut columns = vec![None; 64];
        for channel in 0..thumbnail.num_channels() {
            thumbnail.columns(channel, 0..thumbnail.len_frames(), &mut columns);
        }
        let mut again = Vec::new();
        let _ = thumbnail.write_cache(&mut again, 0);
    }
}

/// A Standard MIDI File, read and written back.
pub fn midi_file(data: &[u8]) {
    use manguebyte_midi::file::MidiFile;

    if let Ok(file) = MidiFile::from_bytes(data) {
        let written = file.to_bytes();
        // What this crate writes, it must read.
        let again = MidiFile::from_bytes(&written);
        assert!(again.is_ok(), "a file it wrote did not read back");
        for tick in [0, 1, 480, u64::from(u32::MAX)] {
            std::hint::black_box(file.tick_to_seconds(tick));
        }
    }
}

/// MIDI the other ways it arrives: a MIDI-CI system exclusive message, the
/// bytes of a MIDI 1.0 stream, one message, and Universal MIDI Packets.
pub fn midi_ci(data: &[u8]) {
    use manguebyte_midi::{MidiMessage, StreamParser};

    let _ = manguebyte_midi::ci::parse(data);
    let _ = MidiMessage::from_bytes(data);

    let mut parser = StreamParser::new(256);
    for &byte in data {
        parser.feed(byte, |event| {
            std::hint::black_box(&event);
        });
    }

    let words: Vec<u32> = data
        .chunks(4)
        .map(|chunk| {
            let mut word = [0u8; 4];
            word[..chunk.len()].copy_from_slice(chunk);
            u32::from_be_bytes(word)
        })
        .collect();
    for packet in manguebyte_midi::ump::packets(&words).flatten() {
        let _ = std::hint::black_box((packet.message().is_ok(), packet.to_midi1()));
    }
}

/// An SFZ instrument: the text parsed, then loaded against a source that
/// holds one tiny file for each sample name the text is likely to use.
pub fn sfz(data: &[u8]) {
    use manguebyte_sampler::{Instrument, MemorySource, Sfz};

    let text = String::from_utf8_lossy(data);
    let mut source = MemorySource::new()
        .with("a.wav", TINY_WAV)
        .with("b.wav", TINY_WAV);
    if let Ok(sfz) = Sfz::parse_with(&text, &mut source) {
        let _ = Instrument::load(&sfz, &mut source);
    }
}

/// A WAV file of eight frames of silence, for the sampler to load.
const TINY_WAV: &[u8] = &[
    b'R', b'I', b'F', b'F', 52, 0, 0, 0, b'W', b'A', b'V', b'E', b'f', b'm', b't', b' ', 16, 0, 0,
    0, 1, 0, 1, 0, 0x44, 0xAC, 0, 0, 0x88, 0x58, 1, 0, 2, 0, 16, 0, b'd', b'a', b't', b'a', 16, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

/// A state document in its text form, loaded and written back.
pub fn state_text(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    if let Ok((document, _)) = manguebyte_state::Document::from_text(&text) {
        let written = document.to_text();
        let again = manguebyte_state::Document::from_text(&written);
        assert!(again.is_ok(), "text it wrote did not load back");
    }
}

/// A state document in its binary form, loaded and written back.
pub fn state_binary(data: &[u8]) {
    if let Ok((document, _)) = manguebyte_state::Document::from_bytes(data) {
        let written = document.to_bytes();
        let again = manguebyte_state::Document::from_bytes(&written);
        assert!(again.is_ok(), "bytes it wrote did not load back");
    }
}

/// The parameter values a plugin saves, as text.
pub fn param_state(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    if let Ok(state) = text.parse::<manguebyte_params::ParamState>() {
        let written = state.to_string();
        let again = written.parse::<manguebyte_params::ParamState>();
        assert_eq!(
            again.as_ref(),
            Ok(&state),
            "state it wrote read back changed"
        );
    }
}

/// An OSC packet, checked, walked and turned into owned values.
pub fn osc(data: &[u8]) {
    if let Ok(packet) = manguebyte_osc::OscPacketRef::parse(data) {
        std::hint::black_box(packet.to_packet());
    }
}

/// The Turtle of an LV2 bundle's plugin file, read the way a host reads a
/// bundle it found on disk: the manifest points at it.
pub fn lv2_turtle(data: &[u8]) {
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);
    const MANIFEST: &str = "@prefix lv2: <http://lv2plug.in/ns/lv2core#> .\n\
        @prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .\n\
        <urn:fuzz:plugin> a lv2:Plugin ;\n\
            lv2:binary <fuzz.so> ;\n\
            rdfs:seeAlso <fuzz.ttl> .\n";

    let folder = std::env::temp_dir().join(format!(
        "manguebyte-fuzz-{}-{}.lv2",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    if std::fs::create_dir_all(&folder).is_err() {
        return;
    }
    let written = std::fs::write(folder.join("manifest.ttl"), MANIFEST).is_ok()
        && std::fs::write(folder.join("fuzz.ttl"), data).is_ok();
    if written {
        let _ = manguebyte_host::lv2::read_bundle(&folder);
        // And the same bytes as the manifest itself.
        let _ = std::fs::write(folder.join("manifest.ttl"), data);
        let _ = manguebyte_host::lv2::read_bundle(&folder);
    }
    let _ = std::fs::remove_dir_all(&folder);
}
