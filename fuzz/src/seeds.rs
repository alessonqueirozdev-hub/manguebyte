//! Where the fuzz corpus starts: files the framework's own tests use and
//! files its own writers produce, so that a fuzzer begins with inputs that
//! get past the first few checks of every parser.

use std::path::{Path, PathBuf};

/// The most bytes a seed file may have. The fuzz targets are run with
/// `-max_len` set to this, and a fuzzer is much faster on small inputs.
pub const MOST_BYTES: u64 = 64 * 1024;

/// One starting input for one target.
pub struct Seed {
    /// The target it is for, as the function in the crate root is named.
    pub target: &'static str,
    /// A name that is unique among the target's seeds.
    pub name: String,
    /// The bytes.
    pub bytes: Vec<u8>,
}

fn seed(target: &'static str, name: impl Into<String>, bytes: impl Into<Vec<u8>>) -> Seed {
    Seed {
        target,
        name: name.into(),
        bytes: bytes.into(),
    }
}

/// The folder of audio files the format tests read.
fn audio_data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/manguebyte-formats/tests/data")
}

/// Every seed there is.
pub fn all() -> Vec<Seed> {
    let mut seeds = audio_files();
    seeds.extend(midi_files());
    seeds.extend(sfz_files());
    seeds.extend(state_documents());
    seeds.extend(param_states());
    seeds.extend(osc_packets());
    seeds.extend(thumbnails());
    seeds.extend(turtle_files());
    seeds
}

/// The test files of `manguebyte-formats` small enough to be seeds, each
/// for the parser of its format and for the one that finds the format.
fn audio_files() -> Vec<Seed> {
    let mut seeds = Vec::new();
    let mut names: Vec<_> = std::fs::read_dir(audio_data())
        .expect("the formats' test data is there")
        .filter_map(|entry| entry.ok())
        .collect();
    names.sort_by_key(|entry| entry.file_name());
    for entry in names {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        let target = match extension {
            "wav" => "wav",
            "aiff" | "aifc" => "aiff",
            "flac" => "flac",
            "mp3" | "mp2" => "mp3",
            "ogg" => "vorbis",
            "opus" => "opus",
            _ => continue,
        };
        if entry.metadata().map_or(true, |m| m.len() > MOST_BYTES) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        seeds.push(seed("audio_reader", name.clone(), bytes.clone()));
        seeds.push(seed(target, name, bytes));
    }
    seeds
}

fn midi_files() -> Vec<Seed> {
    use manguebyte_midi::MidiMessage;
    use manguebyte_midi::file::{MetaEvent, MidiFile, Track};

    let mut track = Track::new();
    track.push_meta(0, MetaEvent::Tempo(500_000));
    for (tick, note) in [(0, 60), (240, 64), (480, 67)] {
        track.push_midi(
            tick,
            MidiMessage::NoteOn {
                channel: 0,
                note,
                velocity: 90,
            },
        );
        track.push_midi(
            tick + 200,
            MidiMessage::NoteOff {
                channel: 0,
                note,
                velocity: 0,
            },
        );
    }
    let single = MidiFile::single_track(480, track.clone()).to_bytes();
    let multi = MidiFile::multi_track(96, vec![Track::new(), track]).to_bytes();
    // The messages of `midi_ci` take bytes of their own: a MIDI-CI Discovery
    // inquiry, a stream with running status, and a note as UMP.
    vec![
        seed("midi_file", "single-track", single),
        seed("midi_file", "two-tracks", multi),
        seed(
            "midi_ci",
            "discovery",
            [
                0x7E, 0x7F, 0x0D, 0x70, 0x02, 0x00, 0x00, 0x00, 0x01, 0x7F, 0x7F, 0x7F, 0x7F, 0x00,
                0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
                0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            ],
        ),
        seed(
            "midi_ci",
            "stream",
            [0x90, 60, 100, 62, 100, 0x80, 60, 0, 0xF8, 0xB0, 7, 100],
        ),
        seed(
            "midi_ci",
            "ump-note",
            [
                0x40, 0x90, 0x3C, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x20, 0x90, 0x3C, 0x64,
            ],
        ),
    ]
}

fn sfz_files() -> Vec<Seed> {
    [
        (
            "regions",
            "<control>\ndefault_path=samples/\n<global>\nvolume=-3\n<group>\nlovel=1 hivel=63\n\
             <region> sample=a.wav lokey=36 hikey=48 pitch_keycenter=40\n\
             <region> sample=b.wav key=50 loop_mode=loop_continuous loop_start=1 loop_end=6\n",
        ),
        (
            "envelope-and-filter",
            "<group> ampeg_attack=0.01 ampeg_release=0.3 fil_type=lpf_2p cutoff=2000 resonance=3\n\
             <region> sample=a.wav lokey=0 hikey=127 // everything\n\
             /* a comment\n over lines */\n\
             <region> sample=*sine key=60 tune=-12 pan=-50\n",
        ),
        (
            "controllers-and-rounds",
            "<region> sample=a.wav key=60 seq_length=2 seq_position=1 lorand=0 hirand=0.5\n\
             <region> sample=b.wav key=60 seq_length=2 seq_position=2 hicc7=64 locc1=10 amp_veltrack=50\n\
             <region> sample=a.wav key=61 trigger=release off_by=1 group=1\n",
        ),
        ("empty", ""),
    ]
    .into_iter()
    .map(|(name, text)| seed("sfz", name, text))
    .collect()
}

fn state_documents() -> Vec<Seed> {
    use manguebyte_state::{Document, ParamRef};

    let mut doc = Document::new("instrument");
    doc.set_schema(3);
    doc.edit("Build", |tx| {
        let root = tx.root();
        tx.set(root, "name", "Kit \"Mangue\"\nline two")?;
        tx.set(root, "gain", 0.1)?;
        let params = tx.add_child(root, "params")?;
        let zone = tx.add_child(root, "zone")?;
        tx.set(zone, "key", -60)?;
        tx.set(zone, "loop", true)?;
        tx.set(zone, "sample", vec![0u8, 1, 0xfe, 0xff])?;
        tx.set(zone, "follows", params)?;
        tx.set(zone, "modulates", ParamRef::new("env.attack").unwrap())?;
        let nested = tx.add_child(zone, "layer")?;
        tx.add_child(nested, "leaf")?;
        Ok(())
    })
    .unwrap();
    vec![
        seed("state_text", "instrument", doc.to_text()),
        seed("state_binary", "instrument", doc.to_bytes()),
        seed("state_text", "empty", Document::new("empty").to_text()),
        seed("state_binary", "empty", Document::new("empty").to_bytes()),
    ]
}

fn param_states() -> Vec<Seed> {
    vec![
        seed(
            "param_state",
            "numbers",
            "manguebyte-params 1\ncutoff=1000\nbypass=0\nvoices=8\n",
        ),
        seed(
            "param_state",
            "names",
            "manguebyte-params 2\ncutoff=1234.567\nshape=\"Saw\"\nlabel=\"say \\\"hi\\\"\\n\"\n",
        ),
    ]
}

fn osc_packets() -> Vec<Seed> {
    use manguebyte_osc::OscArgRef;

    let mut out = [0u8; 256];
    let size = manguebyte_osc::encode_message(
        &mut out,
        "/mixer/1/gain",
        &[
            OscArgRef::Float(0.5),
            OscArgRef::Int(-3),
            OscArgRef::String("a"),
            OscArgRef::Blob(&[1, 2, 3]),
        ],
    )
    .unwrap();
    let message = out[..size].to_vec();
    // A bundle: "#bundle", a time tag, and the message with its size.
    let mut bundle = b"#bundle\0".to_vec();
    bundle.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 1]);
    bundle.extend_from_slice(&(message.len() as u32).to_be_bytes());
    bundle.extend_from_slice(&message);
    vec![
        seed("osc", "message", message),
        seed("osc", "bundle", bundle),
        seed("osc", "no-type-tags", b"/ping\0\0\0".to_vec()),
    ]
}

fn thumbnails() -> Vec<Seed> {
    use manguebyte_formats::thumbnail::Thumbnail;

    let mut thumbnail = Thumbnail::new(2, 48_000, 64);
    let samples: Vec<f32> = (0..2_048)
        .map(|i| ((i as f32) * 0.05).sin() * 0.8)
        .collect();
    thumbnail.push_interleaved(&samples);
    let mut bytes = Vec::new();
    thumbnail.write_cache(&mut bytes, 7).unwrap();
    vec![seed("thumbnail_cache", "stereo", bytes)]
}

fn turtle_files() -> Vec<Seed> {
    let plugin = "@prefix lv2: <http://lv2plug.in/ns/lv2core#> .\n\
        @prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .\n\
        @prefix doap: <http://usefulinc.com/ns/doap#> .\n\
        @prefix atom: <http://lv2plug.in/ns/ext/atom#> .\n\
        @prefix unit: <http://lv2plug.in/ns/extensions/units#> .\n\
        \n\
        <urn:fuzz:plugin>\n\
            a lv2:Plugin , lv2:InstrumentPlugin ;\n\
            doap:name \"Fuzz\"@en , \"Fuzz\" ;\n\
            lv2:binary <fuzz.so> ;\n\
            lv2:port [\n\
                a lv2:InputPort , lv2:ControlPort ;\n\
                lv2:index 0 ;\n\
                lv2:symbol \"gain\" ;\n\
                lv2:name \"Gain\" ;\n\
                lv2:default 0.5 ; lv2:minimum 0.0 ; lv2:maximum 1.0 ;\n\
                unit:unit unit:db ;\n\
            ] , [\n\
                a lv2:OutputPort , lv2:AudioPort ;\n\
                lv2:index 1 ;\n\
                lv2:symbol \"out\" ;\n\
                lv2:name \"Out\" ;\n\
            ] , [\n\
                a lv2:InputPort , atom:AtomPort ;\n\
                atom:bufferType atom:Sequence ;\n\
                lv2:index 2 ; lv2:symbol \"events\" ; lv2:name \"Events\" ;\n\
            ] .\n";
    vec![seed("lv2_turtle", "plugin", plugin)]
}
