//! Runs every fuzz target on stable Rust, over every seed and over every
//! input that ever made one of them fail, so that a bug a fuzzer found
//! stays fixed without a fuzzer to find it again.
//!
//! The failing inputs are the files in `fuzz/regressions/<target>/`; a
//! fuzzer's `crash-…` file goes there, under a name that says what it was,
//! with the fix.

use std::path::Path;

use manguebyte_fuzz::seeds;

/// What a fuzz target does with one input.
type Run = fn(&[u8]);

/// Every target by name, as `fuzz_targets/<name>.rs` calls it.
const TARGETS: &[(&str, Run)] = &[
    ("wav", manguebyte_fuzz::wav),
    ("aiff", manguebyte_fuzz::aiff),
    ("flac", manguebyte_fuzz::flac),
    ("mp3", manguebyte_fuzz::mp3),
    ("vorbis", manguebyte_fuzz::vorbis),
    ("opus", manguebyte_fuzz::opus),
    ("audio_reader", manguebyte_fuzz::audio_reader),
    ("thumbnail_cache", manguebyte_fuzz::thumbnail_cache),
    ("midi_file", manguebyte_fuzz::midi_file),
    ("midi_ci", manguebyte_fuzz::midi_ci),
    ("sfz", manguebyte_fuzz::sfz),
    ("state_text", manguebyte_fuzz::state_text),
    ("state_binary", manguebyte_fuzz::state_binary),
    ("param_state", manguebyte_fuzz::param_state),
    ("osc", manguebyte_fuzz::osc),
    ("lv2_turtle", manguebyte_fuzz::lv2_turtle),
];

fn target(name: &str) -> Run {
    TARGETS
        .iter()
        .find(|(known, _)| *known == name)
        .unwrap_or_else(|| panic!("no fuzz target called {name}"))
        .1
}

#[test]
fn every_target_has_a_fuzz_target_file_and_a_seed() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("fuzz_targets");
    let mut files: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| {
            let name = entry.unwrap().file_name().into_string().unwrap();
            name.trim_end_matches(".rs").to_owned()
        })
        .collect();
    files.sort();
    let mut names: Vec<&str> = TARGETS.iter().map(|(name, _)| *name).collect();
    names.sort_unstable();
    assert_eq!(files, names);

    let seeds = seeds::all();
    for name in names {
        assert!(
            seeds.iter().any(|seed| seed.target == name),
            "{name} has no seed"
        );
    }
}

#[test]
fn every_seed_runs_clean() {
    let seeds = seeds::all();
    assert!(seeds.len() > 60, "{} seeds", seeds.len());
    for seed in &seeds {
        target(seed.target)(&seed.bytes);
    }
}

/// What a fuzzer does first, without the coverage: every seed cut short at
/// a few places and with a byte changed at a few places.
#[test]
fn damaged_seeds_run_clean() {
    for seed in &seeds::all() {
        let run = target(seed.target);
        let len = seed.bytes.len();
        for cut in [0, 1, 7, len / 2, len.saturating_sub(1)] {
            run(&seed.bytes[..cut.min(len)]);
        }
        for at in [0, 4, 12, len / 3, len.saturating_sub(2)] {
            for value in [0x00, 0xFF] {
                let mut bytes = seed.bytes.clone();
                if let Some(byte) = bytes.get_mut(at) {
                    *byte = value;
                    run(&bytes);
                }
            }
        }
    }
}

#[test]
fn inputs_that_once_failed_run_clean() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("regressions");
    let Ok(folders) = std::fs::read_dir(&root) else {
        return;
    };
    for folder in folders {
        let folder = folder.unwrap().path();
        if !folder.is_dir() {
            continue;
        }
        let run = target(folder.file_name().unwrap().to_str().unwrap());
        for file in std::fs::read_dir(&folder).unwrap() {
            let path = file.unwrap().path();
            if path.file_name().is_some_and(|name| name == ".gitkeep") {
                continue;
            }
            run(&std::fs::read(&path).unwrap());
        }
    }
}
