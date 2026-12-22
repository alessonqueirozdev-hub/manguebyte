//! Hosts plugins made by other people and checks that they behave.
//!
//! `cargo run --release -p manguebyte-host --example plugin_probe -- [options] <path>...`
//!
//! Each path is a plugin file or bundle (`.clap`, `.vst3`, `.lv2`,
//! `.component`) or a folder, which is searched for them. For every plugin
//! in every library the probe:
//!
//! 1. creates it and reads its parameters, buses and latency;
//! 2. activates it at 44.1, 48 and 96 kHz with block sizes that are not
//!    powers of two, plays a chord into an instrument or noise into an
//!    effect, then silence, and checks that the output is finite and does
//!    not run away, that no block failed, that processing is faster than
//!    real time, and how long the sound lasts after the input stops (against
//!    the tail the plugin reports);
//! 3. moves its parameters to their minimum and maximum while it sounds;
//! 4. saves its state, changes a parameter, restores the state in the same
//!    instance and in a new one, and checks that the values come back;
//!    (A new instance is set up for a sample rate before it is given the
//!    state, as most hosts do; `--state-before-setup` gives it the state
//!    first, which some plugins do not survive.)
//! 5. with `--editor`, on Linux, opens its editor in a window on the X
//!    server named by `DISPLAY` and runs the application's loop for a
//!    while, with audio processing at the same time.
//!
//! What would make a host unusable is a failure (the exit status is 1): a
//! plugin that cannot be loaded, created, activated or restored, a
//! non-finite or runaway output, a failed block, a state that does not come
//! back, an editor that cannot be opened. What deserves a look is a
//! warning: a silent instrument, a tail longer than the plugin said,
//! processing slower than half of real time.
//!
//! The probe loads the code it is told to, and a plugin that crashes takes
//! it down: run it once per bundle, as the third-party workflow does, so the
//! crash is the bundle's.
#![allow(clippy::too_many_lines)]

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use manguebyte_core::AudioBuffer;
use manguebyte_dsp::event::{Event, EventBuffer, EventKind, NoteRef};
use manguebyte_dsp::{ProcessContext, Processor, Transport};
use manguebyte_host::any::{Library, Plugin, PluginEntry};

/// A frame budget for one run: this many seconds with the note held, then
/// this many of silence.
const HELD: f64 = 1.0;
const TOTAL: f64 = 8.0;
/// Output above this is a plugin running away (+30 dBFS).
const RUNAWAY: f32 = 31.6;
/// Output above this is worth a look (+6 dBFS).
const LOUD: f32 = 2.0;
/// Quieter than this is silence (-80 dBFS).
const SILENCE: f32 = 1.0e-4;

/// What the probe has found.
#[derive(Default)]
struct Log {
    failures: usize,
    warnings: usize,
    /// Give a new instance its saved state before it has been set up for a
    /// sample rate (`--state-before-setup`), instead of after.
    state_before_setup: bool,
}

impl Log {
    fn info(&self, text: impl AsRef<str>) {
        println!("    {}", text.as_ref());
    }
    /// Names what is about to run, so that the log of a plugin that crashes
    /// says where (the output is flushed at the end of every line).
    fn stage(&self, text: impl AsRef<str>) {
        println!("    > {}", text.as_ref());
    }
    fn warn(&mut self, text: impl AsRef<str>) {
        self.warnings += 1;
        println!("    WARNING: {}", text.as_ref());
    }
    fn fail(&mut self, text: impl AsRef<str>) {
        self.failures += 1;
        println!("    FAILURE: {}", text.as_ref());
    }
}

fn main() -> ExitCode {
    let mut editor = false;
    let mut state_before_setup = false;
    let mut paths = Vec::new();
    for argument in std::env::args_os().skip(1) {
        if argument == "--editor" {
            editor = true;
        } else if argument == "--state-before-setup" {
            state_before_setup = true;
        } else {
            paths.push(PathBuf::from(argument));
        }
    }
    if paths.is_empty() {
        eprintln!(
            "usage: plugin_probe [--editor] [--state-before-setup] <plugin file, bundle or folder>..."
        );
        return ExitCode::from(2);
    }
    let mut files = Vec::new();
    for path in &paths {
        find(path, &mut files);
    }
    if files.is_empty() {
        eprintln!("no plugin found in {paths:?}");
        return ExitCode::from(2);
    }
    let mut log = Log {
        state_before_setup,
        ..Log::default()
    };
    let mut plugins = 0;
    for file in &files {
        println!("{}", file.display());
        // SAFETY: loading a plugin runs its code: that is what this program
        // is for, and the third-party workflow pins the bytes it loads.
        let library = match unsafe { Library::load(file) } {
            Ok(library) => library,
            Err(error) => {
                log.fail(format!("does not load: {error}"));
                continue;
            }
        };
        if library.plugins().is_empty() {
            log.fail("the library lists no plugin");
        }
        for entry in library.plugins().iter().take(8) {
            plugins += 1;
            println!(
                "  {} {:?} by {:?} {} [{:?}] {}",
                entry.format, entry.name, entry.vendor, entry.version, entry.kind, entry.id
            );
            probe(&library, entry, editor, &mut log);
        }
    }
    println!(
        "\n{plugins} plugins in {} libraries: {} failures, {} warnings",
        files.len(),
        log.failures,
        log.warnings
    );
    if log.failures == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Puts in `found` the plugin files and bundles at or under `path`.
fn find(path: &Path, found: &mut Vec<PathBuf>) {
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    let is_plugin = match extension.as_deref() {
        Some("clap" | "vst3") => true,
        Some("lv2") => path.join("manifest.ttl").is_file(),
        Some("component") => cfg!(target_os = "macos"),
        _ => false,
    };
    if is_plugin {
        found.push(path.to_owned());
    } else if path.is_dir() {
        let mut children: Vec<_> = std::fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .collect();
        children.sort();
        for child in children {
            find(&child, found);
        }
    }
}

/// How a plugin is played in one run.
struct Run {
    rate: f64,
    max_block: usize,
    pattern: &'static [usize],
}

const RUNS: [Run; 3] = [
    Run {
        rate: 44_100.0,
        max_block: 64,
        pattern: &[64, 17],
    },
    Run {
        rate: 48_000.0,
        max_block: 512,
        pattern: &[512, 480, 37, 1],
    },
    Run {
        rate: 96_000.0,
        max_block: 1024,
        pattern: &[1024, 333],
    },
];

fn probe(library: &Library, entry: &PluginEntry, editor: bool, log: &mut Log) {
    let mut plugin = match library.create(&entry.id) {
        Ok(plugin) => plugin,
        Err(error) => {
            log.fail(format!("cannot be created: {error}"));
            return;
        }
    };
    let params = plugin.params();
    let inputs = plugin.audio_inputs();
    let outputs = plugin.audio_outputs();
    let channels = inputs
        .iter()
        .chain(&outputs)
        .map(|bus| bus.channels as usize)
        .max()
        .unwrap_or(2)
        .clamp(2, 8);
    log.info(format!(
        "{} parameters, {} input buses, {} output buses, notes: {}, editor: {}",
        params.len(),
        inputs.len(),
        outputs.len(),
        plugin.takes_notes(),
        has_editor(&plugin),
    ));
    check_params(&params, &plugin, log);

    for run in &RUNS {
        log.stage(format!("playing at {} Hz", run.rate));
        play(&mut plugin, run, channels, log);
    }
    log.stage("sweeping parameters");
    sweep(&mut plugin, channels, log);
    log.stage("saving and restoring state");
    state(library, entry, &mut plugin, channels, log);
    if editor {
        log.stage("opening the editor");
        open_editor(&mut plugin, channels, log);
    }
}

fn has_editor(plugin: &Plugin) -> bool {
    plugin
        .as_clap()
        .map(manguebyte_host::clap::ClapPlugin::has_editor)
        .or_else(|| {
            plugin
                .as_vst3()
                .map(manguebyte_host::vst3::Vst3Plugin::has_editor)
        })
        .unwrap_or(false)
}

fn check_params(params: &[manguebyte_host::any::Param], plugin: &Plugin, log: &mut Log) {
    let mut ids = std::collections::HashSet::new();
    let mut untexted = 0;
    for param in params {
        if !ids.insert(param.id) {
            log.fail(format!("parameter id {:?} is listed twice", param.id));
        }
        let sane = param.min.is_finite() && param.max.is_finite() && param.default.is_finite();
        if !sane || param.min > param.max {
            log.fail(format!(
                "parameter {:?} has a bad range {}..{} (default {})",
                param.name, param.min, param.max, param.default
            ));
            continue;
        }
        let slack = (param.max - param.min) * 1.0e-6;
        if param.default < param.min - slack || param.default > param.max + slack {
            log.warn(format!(
                "parameter {:?} has its default {} outside {}..{}",
                param.name, param.default, param.min, param.max
            ));
        }
        if plugin.param_to_text(param.id, param.default).is_none() {
            untexted += 1;
        }
    }
    if untexted > 0 {
        log.warn(format!(
            "{untexted} parameters give no text for their value"
        ));
    }
}

/// What a run measured.
#[derive(Default)]
struct Measure {
    peak: f32,
    loud: bool,
    nonfinite: u64,
    /// The last frame, counted from the end of the held input, at which the
    /// output was above [`SILENCE`].
    last_sound: Option<usize>,
    /// Peak while the input was held.
    held_peak: f32,
    seconds_per_second: f64,
}

/// Plays one run through `plugin`, as the host that sends notes to
/// instruments and noise to effects does.
fn render(
    plugin: &mut Plugin,
    run: &Run,
    channels: usize,
    parameters: &[(usize, manguebyte_core::ParamId, f64)],
) -> Result<Measure, manguebyte_host::any::Error> {
    let notes = plugin.takes_notes();
    let mut processor = plugin.activate(run.rate, run.max_block)?;
    let total = (TOTAL * run.rate) as usize;
    let held = (HELD * run.rate) as usize;
    let mut block = AudioBuffer::<f32>::new(channels, run.max_block);
    let mut events = EventBuffer::with_capacity(32);
    let mut measure = Measure::default();
    let mut noise = 0x2545_f491_u32;
    let mut position = 0;
    let mut index = 0;
    let mut spent = 0.0;
    while position < total {
        let frames = run.pattern[index % run.pattern.len()].min(total - position);
        index += 1;
        block.set_num_frames(frames);
        events.clear();
        let mut at = |frame: usize, kind| {
            if (position..position + frames).contains(&frame) {
                let offset = (frame - position) as u32;
                let _ = events.push(Event { offset, kind });
            }
        };
        if notes {
            for (id, key) in [60_u8, 64, 67].into_iter().enumerate() {
                let note = NoteRef::with_id(0, key, id as u32 + 1);
                at(
                    0,
                    EventKind::NoteOn {
                        note,
                        velocity: 0.8,
                    },
                );
                at(
                    held,
                    EventKind::NoteOff {
                        note,
                        velocity: 0.0,
                    },
                );
            }
        }
        for &(frame, param, value) in parameters {
            at(frame, EventKind::ParamValue { param, value });
        }
        for (channel, samples) in block.iter_channels_mut().enumerate() {
            for (n, sample) in samples.iter_mut().enumerate() {
                *sample = if notes || position + n >= held {
                    0.0
                } else {
                    // Noise, a little different in each channel.
                    noise = noise
                        .wrapping_mul(1_664_525)
                        .wrapping_add(1_013_904_223 + channel as u32);
                    ((noise >> 8) as f32 / 8_388_608.0 - 1.0) * 0.25
                };
            }
        }
        let transport = Transport::playing_at(120.0);
        let started = Instant::now();
        processor.process_with(&mut block, &ProcessContext::new(&events, &transport));
        spent += started.elapsed().as_secs_f64();
        for samples in block.iter_channels() {
            for (n, &sample) in samples.iter().enumerate() {
                if !sample.is_finite() {
                    measure.nonfinite += 1;
                    continue;
                }
                let magnitude = sample.abs();
                measure.peak = measure.peak.max(magnitude);
                if position + n < held {
                    measure.held_peak = measure.held_peak.max(magnitude);
                } else if magnitude > SILENCE {
                    measure.last_sound = Some(position + n - held);
                }
            }
        }
        position += frames;
    }
    measure.loud = measure.peak > LOUD;
    measure.seconds_per_second = spent / TOTAL;
    drop(processor);
    plugin.deactivate()?;
    Ok(measure)
}

fn play(plugin: &mut Plugin, run: &Run, channels: usize, log: &mut Log) {
    let label = format!("{} Hz, blocks {:?}", run.rate, run.pattern);
    let measure = match render(plugin, run, channels, &[]) {
        Ok(measure) => measure,
        Err(error) => {
            log.fail(format!("{label}: {error}"));
            return;
        }
    };
    let latency = plugin.latency();
    let tail = reported_tail(plugin);
    let heard = measure
        .last_sound
        .map(|frames| frames as f64 / run.rate)
        .unwrap_or(0.0);
    log.info(format!(
        "{label}: peak {:.3}, heard for {heard:.2} s after the input stopped, latency {latency} frames, \
         tail {tail}, {:.1}% of real time",
        measure.peak,
        measure.seconds_per_second * 100.0,
    ));
    if measure.nonfinite > 0 {
        log.fail(format!(
            "{label}: {} samples were NaN or infinite",
            measure.nonfinite
        ));
    }
    if measure.peak > RUNAWAY {
        log.fail(format!(
            "{label}: the output reached {:.1} (+30 dBFS is the limit)",
            measure.peak
        ));
    } else if measure.loud {
        log.warn(format!(
            "{label}: the output reached {:.2} (above +6 dBFS)",
            measure.peak
        ));
    }
    if plugin.failed_blocks() > 0 {
        log.fail(format!(
            "{label}: {} blocks came out silent because the plugin failed",
            plugin.failed_blocks()
        ));
    }
    if measure.seconds_per_second > 4.0 {
        log.fail(format!(
            "{label}: processing took {:.1} times real time",
            measure.seconds_per_second
        ));
    } else if measure.seconds_per_second > 0.5 {
        log.warn(format!(
            "{label}: processing took {:.0}% of real time",
            measure.seconds_per_second * 100.0
        ));
    }
    if f64::from(latency) > run.rate {
        log.fail(format!(
            "{label}: a latency of {latency} frames is over a second"
        ));
    }
    if measure.held_peak <= SILENCE && plugin.takes_notes() && !plugin.audio_outputs().is_empty() {
        log.warn(format!(
            "{label}: the instrument stayed silent while a chord was held"
        ));
    }
    if heard * run.rate >= (TOTAL - HELD) * run.rate - 1.0 {
        // Sound to the very end of the run.
        match plugin_tail_frames(plugin) {
            Some(frames) if f64::from(frames) < (TOTAL - HELD) * run.rate => log.warn(format!(
                "{label}: the plugin reported a tail of {frames} frames and was still sounding {:.1} s after its input stopped",
                TOTAL - HELD
            )),
            _ => log.info(format!("{label}: still sounding at the end of the run (a drone, or an infinite tail)")),
        }
    }
}

/// The tail the plugin reports, as text.
fn reported_tail(plugin: &Plugin) -> String {
    if let Some(tail) = plugin
        .as_clap()
        .and_then(manguebyte_host::clap::ClapPlugin::tail)
    {
        format!("{tail:?}")
    } else if let Some(plugin) = plugin.as_vst3() {
        format!("{:?}", plugin.tail())
    } else if let Some(plugin) = plugin.as_au() {
        format!("{} s", plugin.tail_seconds())
    } else {
        "unreported".to_owned()
    }
}

/// The tail the plugin reports, in frames, if it reports a finite one.
fn plugin_tail_frames(plugin: &Plugin) -> Option<u32> {
    use manguebyte_host::clap::Tail as ClapTail;
    use manguebyte_host::vst3::Tail as Vst3Tail;
    if let Some(ClapTail::Frames(frames)) = plugin
        .as_clap()
        .and_then(manguebyte_host::clap::ClapPlugin::tail)
    {
        Some(frames)
    } else if let Some(Vst3Tail::Frames(frames)) = plugin
        .as_vst3()
        .map(manguebyte_host::vst3::Vst3Plugin::tail)
    {
        Some(frames)
    } else {
        None
    }
}

/// The parameters worth moving: not hidden, not read-only, not bypass.
fn movable(plugin: &Plugin) -> Vec<manguebyte_host::any::Param> {
    plugin
        .params()
        .into_iter()
        .filter(|p| !p.hidden && !p.read_only && !p.bypass && p.automatable && p.max > p.min)
        .collect()
}

/// Moves the first parameters to their ends while the plugin sounds.
fn sweep(plugin: &mut Plugin, channels: usize, log: &mut Log) {
    let moved: Vec<_> = movable(plugin).into_iter().take(32).collect();
    if moved.is_empty() {
        log.info("sweep: no parameter to move");
        return;
    }
    let run = &RUNS[1];
    let held = (HELD * run.rate) as usize;
    let mut schedule = Vec::new();
    for (n, param) in moved.iter().enumerate() {
        let at = 2_000 + n * 1_500;
        schedule.push((at, param.id, param.max));
        schedule.push((at + 700, param.id, param.min));
    }
    // Everything moves while the input is held, then returns to its default.
    schedule.retain(|&(at, ..)| at < held);
    for param in &moved {
        schedule.push((held + 100, param.id, param.default));
    }
    match render(plugin, run, channels, &schedule) {
        Ok(measure) => {
            log.info(format!(
                "sweep of {} parameters: peak {:.3}",
                moved.len(),
                measure.peak
            ));
            if measure.nonfinite > 0 {
                log.fail(format!(
                    "sweep: {} samples were NaN or infinite",
                    measure.nonfinite
                ));
            }
            // With a gain at its largest a level far above full scale is what
            // the parameter asks for; only a plugin's own limits are worth a
            // look, and not a failure.
            if measure.peak > RUNAWAY {
                log.warn(format!(
                    "sweep: the output reached {:.1} with a parameter at an end of its range",
                    measure.peak
                ));
            }
            if plugin.failed_blocks() > 0 {
                log.fail(format!("sweep: {} blocks failed", plugin.failed_blocks()));
            }
        }
        Err(error) => log.fail(format!("sweep: {error}")),
    }
}

/// The value a parameter should take to be unmistakably not `from`.
fn elsewhere(param: &manguebyte_host::any::Param, from: f64) -> f64 {
    let middle = (param.min + param.max) / 2.0;
    if (from - middle).abs() > (param.max - param.min) * 0.25 {
        middle
    } else if from < middle {
        param.max
    } else {
        param.min
    }
}

fn state(
    library: &Library,
    entry: &PluginEntry,
    plugin: &mut Plugin,
    channels: usize,
    log: &mut Log,
) {
    let moved: Vec<_> = movable(plugin).into_iter().take(64).collect();
    if moved.is_empty() {
        log.info("state: no parameter to restore");
        return;
    }
    let saved = match plugin.save_state() {
        Ok(saved) => saved,
        Err(error) => {
            log.fail(format!("state: cannot be saved: {error}"));
            return;
        }
    };
    let before: Vec<_> = moved
        .iter()
        .map(|p| (p, plugin.param_value(p.id)))
        .collect();
    let tolerance = |p: &manguebyte_host::any::Param| (p.max - p.min).abs() * 1.0e-3 + 1.0e-9;
    // Every parameter is moved somewhere else, and the ones that took the
    // move are the ones the restore is asked to put back. A parameter that
    // is no part of the plugin's state (derived from another, or only
    // meaningful with a certain effect chosen) may stay where it was moved
    // to; a restore that puts back none of them is no restore.
    for (param, was) in &before {
        if let Some(was) = was {
            if let Err(error) = plugin.set_param(param.id, elsewhere(param, *was)) {
                log.info(format!("state: cannot change {:?}: {error}", param.name));
            }
        }
    }
    let _ = plugin.pump();
    let took: Vec<usize> = before
        .iter()
        .enumerate()
        .filter(|(_, (param, was))| {
            matches!((was, plugin.param_value(param.id)),
                (Some(was), Some(now)) if (was - now).abs() > tolerance(param))
        })
        .map(|(index, _)| index)
        .collect();
    if let Err(error) = plugin.load_state(&saved) {
        log.fail(format!("state: cannot be restored: {error}"));
        return;
    }
    let _ = plugin.pump();
    let count_returned = |plugin: &Plugin| {
        took.iter()
            .filter(|&&index| {
                let (param, was) = &before[index];
                matches!((was, plugin.param_value(param.id)),
                    (Some(was), Some(now)) if (was - now).abs() <= tolerance(param))
            })
            .count()
    };
    let mut returned = count_returned(plugin);
    log.info(format!(
        "state: {} bytes; of {} parameters moved, {} took the move and {returned} came back on restore",
        saved.len(),
        before.len(),
        took.len(),
    ));
    if returned < took.len() {
        // Some plugins take a loaded state up when they next process (the
        // main thread only hands it over). A host that runs audio and reads
        // the values again sees what a person sees: so do the same.
        log.stage("state: running audio, then reading the values again");
        match render(plugin, &RUNS[0], channels, &[]) {
            Ok(_) => {
                let _ = plugin.pump();
                let later = count_returned(plugin);
                log.info(format!(
                    "state: {later} of {} are back after audio ran",
                    took.len()
                ));
                if returned == 0 && later > 0 {
                    log.warn("state: the plugin takes a loaded state up only once audio runs");
                }
                returned = returned.max(later);
            }
            Err(error) => log.fail(format!("state: does not play after a restore: {error}")),
        }
    }
    if saved.is_empty() {
        log.warn("state: the saved state is empty");
    }
    if !took.is_empty() && returned == 0 {
        log.fail(
            "state: loading the saved state put back none of the parameters that were moved, \
             not even after audio ran",
        );
    } else if returned < took.len() {
        log.warn(format!(
            "state: {} of {} moved parameters did not come back (perhaps no part of the state)",
            took.len() - returned,
            took.len()
        ));
    }
    // A new instance given the same bytes, and then played.
    log.stage("state: a new instance takes the saved state");
    match library.create(&entry.id) {
        Ok(mut fresh) => {
            if !log.state_before_setup {
                // Most hosts set a plugin up for the sample rate before they
                // give it its state: so does the probe, unless it is asked
                // for the other order.
                match fresh.activate(48_000.0, 512) {
                    Ok(processor) => drop(processor),
                    Err(error) => {
                        log.fail(format!("state: a new instance cannot be set up: {error}"));
                        return;
                    }
                }
                if let Err(error) = fresh.deactivate() {
                    log.fail(format!(
                        "state: a new instance cannot be deactivated: {error}"
                    ));
                    return;
                }
            }
            if let Err(error) = fresh.load_state(&saved) {
                log.fail(format!("state: a new instance cannot take it: {error}"));
                return;
            }
            let _ = fresh.pump();
            let mut mismatched = 0;
            for (param, was) in &before {
                let now = fresh.param_value(param.id);
                if matches!((was, now), (Some(was), Some(now)) if (was - now).abs() > tolerance(param))
                {
                    mismatched += 1;
                }
            }
            if mismatched > 0 {
                log.warn(format!(
                    "state: a new instance has {mismatched} of {} values different from the saved ones",
                    before.len()
                ));
            }
            log.stage("state: the new instance plays");
            match render(&mut fresh, &RUNS[0], channels, &[]) {
                Ok(measure) if measure.nonfinite == 0 && measure.peak <= RUNAWAY => {}
                Ok(measure) => log.fail(format!(
                    "state: the restored instance gave {} bad samples, peak {}",
                    measure.nonfinite, measure.peak
                )),
                Err(error) => log.fail(format!(
                    "state: the restored instance does not play: {error}"
                )),
            }
        }
        Err(error) => log.fail(format!(
            "state: a second instance cannot be created: {error}"
        )),
    }
    // The original still plays after all that.
    log.stage("state: the original plays again");
    match render(plugin, &RUNS[0], channels, &[]) {
        Ok(measure) if measure.nonfinite == 0 && measure.peak <= RUNAWAY => {}
        Ok(measure) => log.fail(format!(
            "state: after the restore the plugin gave {} bad samples, peak {}",
            measure.nonfinite, measure.peak
        )),
        Err(error) => log.fail(format!(
            "state: after the restore the plugin does not play: {error}"
        )),
    }
}

// --- The editor ---------------------------------------------------------------

#[cfg(not(target_os = "linux"))]
fn open_editor(plugin: &mut Plugin, _channels: usize, log: &mut Log) {
    if has_editor(plugin) {
        log.info(
            "editor: not opened here; the probe opens editors on X11 only (docs/HAND_TESTS.md)",
        );
    }
}

#[cfg(target_os = "linux")]
fn open_editor(plugin: &mut Plugin, channels: usize, log: &mut Log) {
    x11::open(plugin, channels, log);
}

#[cfg(target_os = "linux")]
mod x11 {
    use std::os::fd::BorrowedFd;
    use std::time::{Duration, Instant};

    use manguebyte_core::AudioBuffer;
    use manguebyte_dsp::event::{Event, EventBuffer, EventKind, NoteRef};
    use manguebyte_dsp::{ProcessContext, Processor, Transport};
    use manguebyte_host::any::Plugin;
    use manguebyte_host::clap::{ClapPlugin, HostEvent as ClapEvent};
    use manguebyte_host::editor::{EditorRequest, EditorSize, FdInterest, FdWatch, ParentWindow};
    use manguebyte_host::vst3::{HostEvent as Vst3Event, Vst3Plugin};
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use x11rb::connection::Connection as _;
    use x11rb::protocol::xproto::{
        ConfigureWindowAux, ConnectionExt as _, CreateWindowAux, EventMask, ImageFormat,
        WindowClass,
    };
    use x11rb::rust_connection::RustConnection;

    use super::Log;

    /// The editor of a CLAP or a VST 3 plugin.
    enum Ed<'a> {
        Clap(&'a mut ClapPlugin),
        Vst3(&'a mut Vst3Plugin),
    }

    /// What `pump` said about the editor.
    enum Asked {
        Resize(EditorSize),
        Closed,
    }

    impl Ed<'_> {
        /// `Ok(None)` for a plugin that turns out to have no editor: VST 3's
        /// `has_editor` only says that there is a controller.
        fn open(&mut self, parent: u32) -> Result<Option<EditorSize>, String> {
            use manguebyte_host::vst3::Vst3Error;
            let parent = ParentWindow::x11(u64::from(parent)).expect("not zero");
            match self {
                Ed::Clap(p) => p
                    .open_editor(parent, Some(1.0))
                    .map(Some)
                    .map_err(|e| e.to_string()),
                Ed::Vst3(p) => match p.open_editor(parent, Some(1.0)) {
                    Ok(size) => Ok(Some(size)),
                    Err(Vst3Error::NoView | Vst3Error::NoController) => Ok(None),
                    Err(error) => Err(error.to_string()),
                },
            }
        }
        fn close(&mut self) {
            match self {
                Ed::Clap(p) => p.close_editor(),
                Ed::Vst3(p) => p.close_editor(),
            }
        }
        fn size(&self) -> Option<EditorSize> {
            match self {
                Ed::Clap(p) => p.editor_size(),
                Ed::Vst3(p) => p.editor_size(),
            }
        }
        fn set_size(&mut self, size: EditorSize) {
            let _ = match self {
                Ed::Clap(p) => p.set_editor_size(size).map(drop).map_err(drop),
                Ed::Vst3(p) => p.set_editor_size(size).map(drop).map_err(drop),
            };
        }
        fn fds(&self) -> Vec<FdWatch> {
            match self {
                Ed::Clap(p) => p.editor_fds(),
                Ed::Vst3(p) => p.editor_fds(),
            }
        }
        fn fd_ready(&mut self, fd: i32) {
            let ready = FdInterest {
                read: true,
                ..FdInterest::default()
            };
            match self {
                Ed::Clap(p) => p.editor_fd_ready(fd, ready),
                Ed::Vst3(p) => p.editor_fd_ready(fd, ready),
            }
        }
        fn next_timer(&self) -> Option<Instant> {
            match self {
                Ed::Clap(p) => p.next_editor_timer(),
                Ed::Vst3(p) => p.next_editor_timer(),
            }
        }
        fn pump(&mut self) -> Vec<Asked> {
            match self {
                Ed::Clap(p) => p
                    .pump()
                    .into_iter()
                    .filter_map(|event| match event {
                        ClapEvent::Editor(EditorRequest::Resize(size)) => Some(Asked::Resize(size)),
                        ClapEvent::Editor(EditorRequest::Closed) => Some(Asked::Closed),
                        _ => None,
                    })
                    .collect(),
                Ed::Vst3(p) => p
                    .pump()
                    .into_iter()
                    .filter_map(|event| match event {
                        Vst3Event::Editor(EditorRequest::Resize(size)) => Some(Asked::Resize(size)),
                        Vst3Event::Editor(EditorRequest::Closed) => Some(Asked::Closed),
                        _ => None,
                    })
                    .collect(),
            }
        }
    }

    pub(super) fn open(plugin: &mut Plugin, channels: usize, log: &mut Log) {
        if !super::has_editor(plugin) {
            log.info("editor: the plugin has none");
            return;
        }
        let (conn, number) = match RustConnection::connect(None) {
            Ok(connected) => connected,
            Err(error) => {
                log.fail(format!("editor: no X server (DISPLAY): {error}"));
                return;
            }
        };
        let root = conn.setup().roots[number].root;
        // A processor that runs while the editor is open, as in a host.
        let notes = plugin.takes_notes();
        let mut processor = match plugin.activate(48_000.0, 512) {
            Ok(processor) => Some(processor),
            Err(error) => {
                log.fail(format!("editor: cannot be activated: {error}"));
                return;
            }
        };
        let mut editor = if let Some(p) = plugin.as_clap_mut() {
            Ed::Clap(p)
        } else if let Some(p) = plugin.as_vst3_mut() {
            Ed::Vst3(p)
        } else {
            log.info("editor: this format's editors are not hosted");
            return;
        };
        let mut block = AudioBuffer::<f32>::new(channels, 512);
        let mut nonfinite = 0_u64;
        let mut peak = 0.0_f32;
        let mut position = 0_u64;
        let mut worked = |processor: &mut Option<Box<dyn Processor<f32> + Send>>| {
            let Some(processor) = processor else { return };
            let mut events = EventBuffer::with_capacity(8);
            if notes && position == 0 {
                let note = NoteRef::with_id(0, 57, 1);
                let _ = events.push(Event {
                    offset: 0,
                    kind: EventKind::NoteOn {
                        note,
                        velocity: 0.8,
                    },
                });
            }
            block.clear();
            let transport = Transport::playing_at(120.0);
            processor.process_with(&mut block, &ProcessContext::new(&events, &transport));
            for samples in block.iter_channels() {
                for &sample in samples {
                    if sample.is_finite() {
                        peak = peak.max(sample.abs());
                    } else {
                        nonfinite += 1;
                    }
                }
            }
            position += 512;
        };

        let mut parent_size = (800_u32, 600_u32);
        for round in 0..2 {
            let id = conn.generate_id().expect("an id");
            conn.create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                id,
                root,
                20,
                30,
                parent_size.0 as u16,
                parent_size.1 as u16,
                0,
                WindowClass::INPUT_OUTPUT,
                x11rb::COPY_FROM_PARENT,
                &CreateWindowAux::new()
                    .override_redirect(1)
                    .event_mask(EventMask::STRUCTURE_NOTIFY),
            )
            .expect("request")
            .check()
            .expect("a parent window");
            conn.map_window(id).expect("request");
            conn.get_input_focus()
                .expect("request")
                .reply()
                .expect("the server answers");
            let opened = Instant::now();
            let size = match editor.open(id) {
                Ok(Some(size)) => size,
                Ok(None) => {
                    log.info("editor: the plugin makes no view");
                    conn.destroy_window(id).expect("request");
                    break;
                }
                Err(error) => {
                    log.fail(format!("editor: cannot be opened (round {round}): {error}"));
                    break;
                }
            };
            let opened_in = opened.elapsed();
            if size.width == 0 || size.height == 0 || size.width > 8192 || size.height > 8192 {
                log.fail(format!(
                    "editor: opens at a size of {}x{}",
                    size.width, size.height
                ));
            }
            // The application's window takes the editor's size.
            parent_size = (size.width.max(1), size.height.max(1));
            conn.configure_window(
                id,
                &ConfigureWindowAux::new()
                    .width(parent_size.0)
                    .height(parent_size.1),
            )
            .expect("request");
            // The loop an application runs: wait for the plugin's descriptors
            // and timers, pump, and keep processing audio.
            let end = Instant::now() + Duration::from_millis(1_500);
            let mut closed = false;
            while Instant::now() < end && !closed {
                let wait = editor
                    .next_timer()
                    .map_or(Duration::from_millis(20), |due| {
                        due.saturating_duration_since(Instant::now())
                    })
                    .min(Duration::from_millis(20));
                let watched: Vec<i32> = editor.fds().into_iter().map(|watch| watch.fd).collect();
                let ready: Vec<i32> = {
                    // SAFETY: a watched descriptor stays open until its plugin
                    // unregisters it, and nothing runs between taking the
                    // list and the end of the poll.
                    let borrowed: Vec<BorrowedFd<'_>> = watched
                        .iter()
                        .map(|&fd| unsafe { BorrowedFd::borrow_raw(fd) })
                        .collect();
                    let mut fds: Vec<PollFd<'_>> = borrowed
                        .iter()
                        .map(|fd| PollFd::new(fd, PollFlags::IN))
                        .collect();
                    if fds.is_empty() {
                        std::thread::sleep(wait);
                    } else {
                        let timeout = Timespec {
                            tv_sec: 0,
                            tv_nsec: i64::from(wait.subsec_nanos()),
                        };
                        let _ = poll(&mut fds, Some(&timeout));
                    }
                    fds.iter()
                        .zip(&watched)
                        .filter(|(fd, _)| !fd.revents().is_empty())
                        .map(|(_, &fd)| fd)
                        .collect()
                };
                for fd in ready {
                    editor.fd_ready(fd);
                }
                for asked in editor.pump() {
                    match asked {
                        Asked::Resize(size) => {
                            parent_size = (size.width.max(1), size.height.max(1));
                            conn.configure_window(
                                id,
                                &ConfigureWindowAux::new()
                                    .width(parent_size.0)
                                    .height(parent_size.1),
                            )
                            .expect("request");
                            editor.set_size(size);
                        }
                        Asked::Closed => closed = true,
                    }
                }
                worked(&mut processor);
            }
            conn.get_input_focus()
                .expect("request")
                .reply()
                .expect("the server answers");
            // What the server shows: a window of one flat colour is a window
            // nothing drew in.
            let shown = editor.size().unwrap_or(size);
            let distinct = distinct_colours(&conn, id, shown);
            log.info(format!(
                "editor (round {round}): {}x{}, opened in {} ms, {distinct} distinct pixel values on screen, \
                 closed by the plugin: {closed}",
                shown.width,
                shown.height,
                opened_in.as_millis()
            ));
            if distinct <= 1 {
                log.warn("editor: nothing is drawn in the window (one flat colour); a plugin that draws with OpenGL needs a GL driver on the server");
            }
            if !closed {
                editor.close();
            }
            conn.destroy_window(id).expect("request");
            conn.get_input_focus()
                .expect("request")
                .reply()
                .expect("the server answers");
        }
        drop(processor);
        if nonfinite > 0 {
            log.fail(format!(
                "editor: {nonfinite} samples were NaN or infinite while the editor was open"
            ));
        }
        log.info(format!("editor: audio peak {peak:.3} while it was open"));
        if let Err(error) = plugin.deactivate() {
            log.fail(format!("editor: cannot be deactivated: {error}"));
        }
    }

    /// How many different pixel values the window of `size` shows, at most
    /// a few hundred counted.
    fn distinct_colours(conn: &RustConnection, window: u32, size: EditorSize) -> usize {
        let width = size.width.min(4096) as u16;
        let height = size.height.min(4096) as u16;
        let Ok(cookie) = conn.get_image(ImageFormat::Z_PIXMAP, window, 0, 0, width, height, !0)
        else {
            return 0;
        };
        let Ok(image) = cookie.reply() else {
            return 0;
        };
        let mut seen = std::collections::HashSet::new();
        for pixel in image.data.chunks_exact(4) {
            seen.insert([pixel[0], pixel[1], pixel[2]]);
            if seen.len() >= 256 {
                break;
            }
        }
        seen.len()
    }
}
