//! Times the framework's processors so that a slowdown shows up.
//!
//! ```text
//! cargo run --release --example perf --no-default-features --features sampler -- \
//!     --baseline benchmarks/baseline.json --out target/perf.json
//! ```
//!
//! Each benchmark renders a few seconds of stereo audio in blocks of 256
//! frames, and is timed as the *fastest* of several rounds, because noise
//! on a shared machine only ever adds time. The fastest round is divided by
//! the time a fixed scalar loop takes on the same machine in the same run,
//! so what is kept is a *cost* in units of that loop, which moves much less
//! than seconds do between one machine and the next, and between a quiet
//! minute and a busy one.
//!
//! With `--baseline`, the cost of every benchmark is compared with the one
//! in that file, and the exit status is 1 if any is more than `--tolerance`
//! (1.5 by default) times as large. A benchmark that is over is timed again
//! twice before it counts. With `--update` the file is written instead.
//! `--out` keeps the whole run, with times in nanoseconds, for the CI
//! artifact. See `benchmarks/README.md`.

use std::collections::BTreeMap;
use std::hint::black_box;
use std::time::{Duration, Instant};

use manguebyte::dsp::event::{Event, EventBuffer, EventKind, NoteRef};
use manguebyte::dsp::fft::{Complex, Fft, RealFft};
use manguebyte::dsp::{
    Compressor, ConvolutionEngine, ConvolutionRouting, ConvolutionSettings, Filter, FilterShape,
    LadderFilter, LadderMode, Oversampled, ProcessContext, ProcessSpec, Processor, Reverb,
    ShaperCurve, StateVariableFilter, SvfMode, Transport, Waveshaper,
};
use manguebyte::graph::Graph;
use manguebyte::prelude::AudioBuffer;
use manguebyte::sampler::{Instrument, MemorySource, Sampler};

const RATE: f64 = 48_000.0;
const BLOCK: usize = 256;
/// Blocks in one run of a processor benchmark: about 1.4 s of audio.
const BLOCKS: usize = 256;
/// Blocks in one round of the sampler benchmark, which costs far more per
/// block than the rest.
const SAMPLER_BLOCKS: usize = 16;
/// Rounds of each benchmark; the fastest counts.
const ROUNDS: usize = 9;

const SPEC: ProcessSpec = ProcessSpec {
    sample_rate: RATE,
    max_block_size: BLOCK,
    num_channels: 2,
};

/// Noise that is the same on every run.
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 8) as f32 / (1u32 << 24) as f32 - 0.5
    }
}

fn programme() -> AudioBuffer<f32> {
    let mut noise = Noise(1);
    let mut buffer = AudioBuffer::<f32>::new(2, BLOCK);
    for channel in buffer.iter_channels_mut() {
        for sample in channel {
            *sample = noise.next() * 0.5;
        }
    }
    buffer
}

/// A benchmark: a name and the work of one round.
struct Bench {
    name: &'static str,
    run: Box<dyn FnMut()>,
}

/// A processor, run over `BLOCKS` blocks of the same noise each round.
fn processor<P: Processor + 'static>(name: &'static str, mut processor: P) -> Bench {
    processor.prepare(&SPEC);
    let input = programme();
    let mut block = programme();
    Bench {
        name,
        run: Box::new(move || {
            for _ in 0..BLOCKS {
                for channel in 0..2 {
                    block
                        .channel_mut(channel)
                        .copy_from_slice(input.channel(channel));
                }
                processor.process(&mut block);
            }
            black_box(block.peak());
        }),
    }
}

// One `push` after another reads as the list it is, with work in between.
#[allow(clippy::vec_init_then_push)]
fn benchmarks() -> Vec<Bench> {
    let mut all = Vec::new();

    all.push(processor(
        "biquad-lowpass",
        Filter::<f32>::new(FilterShape::Lowpass, 1_000.0, 0.7),
    ));
    all.push(processor(
        "biquad-peak",
        Filter::<f32>::new(FilterShape::Peak { gain_db: 6.0 }, 2_500.0, 1.2),
    ));
    all.push(processor(
        "state-variable",
        StateVariableFilter::<f32>::new(SvfMode::Lowpass, 1_000.0, 0.7),
    ));
    all.push(processor(
        "ladder",
        LadderFilter::<f32>::new(LadderMode::Lp24, 1_200.0),
    ));
    all.push(processor(
        "waveshaper",
        Waveshaper::<f32>::new(ShaperCurve::Tanh).with_drive_db(12.0),
    ));
    all.push(processor(
        "oversampled-waveshaper-x4",
        Oversampled::new(
            Waveshaper::<f32>::new(ShaperCurve::Tanh).with_drive_db(12.0),
            4,
        ),
    ));
    all.push(processor("compressor", Compressor::<f32>::new()));
    all.push(processor("reverb", Reverb::<f32>::new()));

    // Two seconds of decaying noise, convolved without latency.
    let mut noise = Noise(7);
    let response: Vec<f32> = (0..96_000)
        .map(|n| noise.next() * (-(n as f32) / 20_000.0).exp())
        .collect();
    let engine = ConvolutionEngine::<f32>::new(
        &[response],
        2,
        ConvolutionRouting::Parallel,
        ConvolutionSettings::new().with_partition_size(256),
    )
    .expect("a response");
    all.push(processor("convolution-2s", engine));

    // The transforms: 2048 points, forward and back.
    let mut fft = Fft::<f32>::new(2_048);
    let mut noise = Noise(3);
    let data: Vec<Complex<f32>> = (0..2_048)
        .map(|_| Complex::new(noise.next(), noise.next()))
        .collect();
    let mut work = data.clone();
    all.push(Bench {
        name: "fft-complex-2048",
        run: Box::new(move || {
            for _ in 0..512 {
                work.copy_from_slice(&data);
                fft.forward(&mut work);
                fft.inverse(&mut work);
            }
            black_box(work[1]);
        }),
    });
    let mut real = RealFft::<f32>::new(4_096);
    let mut noise = Noise(5);
    let signal: Vec<f32> = (0..4_096).map(|_| noise.next()).collect();
    let mut spectrum = vec![Complex::new(0.0, 0.0); real.spectrum_len()];
    let mut back = vec![0.0_f32; 4_096];
    all.push(Bench {
        name: "fft-real-4096",
        run: Box::new(move || {
            for _ in 0..512 {
                real.forward(&signal, &mut spectrum);
                real.inverse(&spectrum, &mut back);
            }
            black_box(back[1]);
        }),
    });

    all.push(sampler_voices());
    all.push(graph());
    all
}

/// Thirty-two voices of a looped sine, held for the whole round.
fn sampler_voices() -> Bench {
    let text = "<region> sample=*sine lokey=0 hikey=127 pitch_keycenter=69 \
                loop_mode=loop_continuous ampeg_release=0.1";
    let instrument =
        Instrument::from_sfz(text, &mut MemorySource::new()).expect("an instrument of one sine");
    let (mut sampler, _loader) = Sampler::<f32>::with_instrument(instrument, 32);
    sampler.prepare(&SPEC);
    let mut buffer = AudioBuffer::<f32>::new(2, BLOCK);
    let mut events = EventBuffer::with_capacity(64);
    let mut first = true;
    Bench {
        name: "sampler-32-voices",
        run: Box::new(move || {
            for turn in 0..SAMPLER_BLOCKS {
                events.clear();
                if first && turn == 0 {
                    for key in 40..72 {
                        events
                            .push(Event {
                                offset: 0,
                                kind: EventKind::NoteOn {
                                    note: NoteRef::new(0, key),
                                    velocity: 0.8,
                                },
                            })
                            .expect("room for the notes");
                    }
                }
                let transport = Transport::STOPPED;
                sampler.process_with(&mut buffer, &ProcessContext::new(&events, &transport));
            }
            first = false;
            black_box(buffer.peak());
        }),
    }
}

/// Sixteen filters in a graph: four chains of four, summed.
fn graph() -> Bench {
    let (mut graph, mut engine) = Graph::<f32>::new(SPEC);
    for chain in 0..4 {
        let mut from = Graph::<f32>::INPUT;
        for stage in 0..4 {
            let frequency = 300.0 * f64::from(1 + chain * 4 + stage);
            let node = graph.add(Filter::<f32>::new(FilterShape::Lowpass, frequency, 0.7));
            graph.connect(from, node).expect("a wire");
            from = node;
        }
        graph.connect(from, Graph::<f32>::OUTPUT).expect("a wire");
    }
    graph.commit().expect("a plan");
    let input = programme();
    let mut block = programme();
    Bench {
        name: "graph-16-biquads",
        run: Box::new(move || {
            for _ in 0..BLOCKS {
                for channel in 0..2 {
                    block
                        .channel_mut(channel)
                        .copy_from_slice(input.channel(channel));
                }
                engine.process(&mut block);
            }
            black_box((block.peak(), graph.len()));
        }),
    }
}

/// The fixed loop everything is measured in units of: a chain of dependent
/// scalar operations, which no compiler turns into anything else.
fn reference() -> Bench {
    Bench {
        name: "reference",
        run: Box::new(|| {
            let mut x = black_box(0.5_f64);
            let mut y = black_box(0.25_f64);
            for _ in 0..4_000_000 {
                x = x * 0.999_9 + y * 0.000_1 + 1e-9;
                y = y * 0.999_8 - x * 0.000_2 + 1e-9;
            }
            black_box((x, y));
        }),
    }
}

/// The fastest of `ROUNDS` rounds of `bench`, in nanoseconds.
fn fastest(bench: &mut Bench) -> f64 {
    (bench.run)(); // Warm up: caches, branch predictors, first-use set-up.
    let mut best = Duration::MAX;
    for _ in 0..ROUNDS {
        let start = Instant::now();
        (bench.run)();
        best = best.min(start.elapsed());
    }
    best.as_secs_f64() * 1e9
}

// --- The files ------------------------------------------------------------

/// `{"name": number, ...}`, a flat object. Written and read here, so that
/// the example needs nothing outside the framework.
fn read_costs(text: &str) -> BTreeMap<String, f64> {
    let mut costs = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim().trim_end_matches(',');
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim().trim_matches('"');
        if let Ok(value) = value.trim().parse::<f64>() {
            costs.insert(name.to_owned(), value);
        }
    }
    costs
}

fn write_costs(costs: &BTreeMap<String, f64>, precision: usize) -> String {
    let mut text = String::from("{\n");
    let last = costs.len().saturating_sub(1);
    for (index, (name, value)) in costs.iter().enumerate() {
        let comma = if index == last { "" } else { "," };
        text.push_str(&format!("  \"{name}\": {value:.precision$}{comma}\n"));
    }
    text.push_str("}\n");
    text
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut baseline, mut out, mut update) = (None, None, None);
    let mut tolerance = 1.5_f64;
    let mut only: Vec<String> = Vec::new();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--baseline" => baseline = args.next(),
            "--out" => out = args.next(),
            "--update" => update = args.next(),
            "--tolerance" => {
                tolerance = args
                    .next()
                    .and_then(|value| value.parse().ok())
                    .expect("--tolerance takes a number, such as 1.5");
            }
            name => only.push(name.to_owned()),
        }
    }

    let mut reference = reference();
    let mut benches = benchmarks();
    benches.retain(|bench| only.is_empty() || only.iter().any(|name| name == bench.name));

    let mut nanoseconds = BTreeMap::new();
    let mut costs = BTreeMap::new();
    let unit = fastest(&mut reference);
    nanoseconds.insert(String::from("reference"), unit);
    println!("{:<28} {:>14.0} ns  (the unit)", "reference", unit);
    for bench in &mut benches {
        let time = fastest(bench);
        let cost = time / unit;
        println!("{:<28} {:>14.0} ns  cost {:>8.4}", bench.name, time, cost);
        nanoseconds.insert(bench.name.to_owned(), time);
        costs.insert(bench.name.to_owned(), cost);
    }

    if let Some(path) = &out {
        // Absolute times and costs together, for the artifact.
        let mut all = BTreeMap::new();
        for (name, time) in &nanoseconds {
            all.insert(format!("{name}.ns"), *time);
        }
        for (name, cost) in &costs {
            all.insert(format!("{name}.cost"), *cost);
        }
        std::fs::write(path, write_costs(&all, 4)).expect("the --out file can be written");
    }
    if let Some(path) = &update {
        std::fs::write(path, write_costs(&costs, 4)).expect("the --update file can be written");
        println!("wrote {path}");
        return;
    }

    let Some(path) = baseline else { return };
    // Until a baseline has been committed there is nothing to compare with:
    // say so, and let the artifact carry the first numbers.
    let Ok(text) = std::fs::read_to_string(&path) else {
        println!("\nno baseline at {path}: nothing to compare with yet");
        return;
    };
    let baseline = read_costs(&text);
    let mut failed = false;
    println!("\nagainst {path}, tolerance {tolerance}x:");
    for bench in &mut benches {
        let Some(&before) = baseline.get(bench.name) else {
            println!("{:<28} not in the baseline", bench.name);
            continue;
        };
        let mut cost = costs[bench.name];
        // Over: time it again, twice, and let the best of all count.
        for _ in 0..2 {
            if cost <= before * tolerance {
                break;
            }
            let unit = fastest(&mut reference);
            cost = cost.min(fastest(bench) / unit);
        }
        let ratio = cost / before;
        let verdict = if cost > before * tolerance {
            failed = true;
            "SLOWER"
        } else {
            "ok"
        };
        println!(
            "{:<28} {:>8.4} against {:>8.4}  {:>5.2}x  {verdict}",
            bench.name, cost, before, ratio
        );
    }
    for name in baseline.keys() {
        if !benches.iter().any(|bench| bench.name == name) && only.is_empty() {
            println!("{name:<28} is in the baseline and no longer measured");
        }
    }
    if failed {
        eprintln!(
            "a benchmark costs more than {tolerance}x its baseline; if that is meant, \
             regenerate the baseline (benchmarks/README.md)"
        );
        std::process::exit(1);
    }
}
