# Benchmarks

`crates/manguebyte/examples/perf.rs` times the framework's processors
(filters, the FFT, convolution, an oversampler, a reverb, sampler voices and a
graph) so that a slowdown shows up. CI runs it in the `perf` job and keeps
the result as the artifact `perf`.

```bash
cargo run --release -p manguebyte --example perf --no-default-features --features sampler
```

## How it measures

- Each benchmark renders about 1.4 s of stereo audio in blocks of 256 frames,
  nine times, and keeps the **fastest** round: noise on a shared machine only
  ever adds time.
- The time is divided by what a fixed scalar loop takes in the same run. What
  is kept is a **cost**, in units of that loop. It moves much less than
  seconds do between machines, and between a quiet minute and a busy one.
- A benchmark whose cost is over its limit is timed twice more before it
  counts, and the best of the three is used.

## What fails CI

`--baseline benchmarks/baseline.json` compares each cost with the one in the
file, and the job fails when one is more than `--tolerance` (1.5) times as
large. Half again is wide on purpose: this is a net for large regressions,
not a profiler. Smaller ones are seen by comparing the artifacts of two runs
(`*.ns` is the time in nanoseconds, `*.cost` the cost).

## When a cost moves on purpose

A change that makes something slower for a reason (more accurate, more
features), or faster, changes the baseline in the same pull request:

1. Open the `perf` job of the pull request's CI run on the `ubuntu-latest`
   runner and download the `perf` artifact.
2. Take the `*.cost` entries of `perf.json`, without the `.cost`, into
   `benchmarks/baseline.json` (or run the example with
   `--update benchmarks/baseline.json` on a machine like CI's, which writes
   them for you).
3. Say in the pull request why.

Run `--update` on a developer machine only to see the shape of the file: its
costs are another processor's, and the CI job will not agree with them.
