# Fuzzing

Coverage-guided fuzz targets for every parser of the framework that reads
bytes someone else made: audio files (WAV, AIFF, FLAC, MP3, Vorbis, Opus, and
the streaming reader that finds the format), peak caches, Standard MIDI
Files, MIDI-CI, MIDI streams and UMP, SFZ, state documents (text and binary),
a plugin's saved parameter state, OSC packets and LV2 Turtle.

The rule every target checks is the one the parsers document: hostile input
is an error or is skipped, never a panic, never an unbounded allocation,
never a hang. The targets also check that what a writer writes its reader
reads.

This is not a member of the framework's workspace. It has its own lock file
and is built by CI's `fuzz` job (nightly, libFuzzer) and `fuzz-replay` job
(stable).

## Run the fuzzers

Needs a nightly toolchain and `cargo install cargo-fuzz`:

```bash
bash fuzz/run.sh 30              # every target, 30 s each
bash fuzz/run.sh 600 sfz osc     # two of them, ten minutes each
```

The first run seeds `fuzz/corpus` from the formats' test files and from what
the framework's own writers produce (`fuzz/src/seeds.rs`). `fuzz/corpus` and
`fuzz/artifacts` are not committed. Machines with little memory should run
one target at a time, as the script does.

## When a target finds something

A crash leaves its input in `fuzz/artifacts/<target>/crash-…`. Reproduce it,
fix the bug, and keep the input as a regression test:

```bash
cargo +nightly fuzz run --features fuzzing sfz fuzz/artifacts/sfz/crash-abc
mkdir -p fuzz/regressions/sfz
cp fuzz/artifacts/sfz/crash-abc fuzz/regressions/sfz/what-it-was
```

`cargo test --manifest-path fuzz/Cargo.toml` (stable) runs every file in
`fuzz/regressions/<target>/` through its target, over the seeds, and over
damaged copies of the seeds. Keep the file small: minimise it with
`cargo fuzz tmin` first.

## Add a target

Write the function in `src/lib.rs`, a one-line `fuzz_targets/<name>.rs`, a
`[[bin]]` entry in `Cargo.toml`, a seed in `src/seeds.rs` and a line in the
table in `tests/replay.rs`, which fails until all of them agree.
