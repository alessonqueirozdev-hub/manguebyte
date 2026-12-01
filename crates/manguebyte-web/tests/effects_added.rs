//! The effects a part's chain has beyond the thirteen of 0.2.0: the formant
//! filter, the tape, the ring modulator, the frequency shifter, the
//! transient shaper, the three-band compressor, the stereo widener and the
//! granular delay. Each is measured through the engine: a sampler part plays
//! a known signal through it, and the output is compared with what the
//! effect says it does, and with the curve the engine draws for it.
//!
//! That they never allocate, whatever they are sent, and that they give the
//! same samples in every quantum with their switches in motion, `realtime.rs`
//! and the effects' quantum test in `effects.rs` check for every effect of
//! `Effect::PART_ORDER`, these among them; the sweeps of their settings are
//! checked here.

mod common;

use common::*;
use manguebyte_dsp::{ProcessSpec, Processor, TapeSaturation};
use manguebyte_web::{Chain, Effect, Engine, EventRecord, InstrumentKind, Visual, ids};

/// A setting moved on a frame: the frame, the parameter and the value.
type Sweep = (u64, &'static str, f64);

/// The effects added after 0.2.0, in the order of their codes.
const ADDED: [Effect; 8] = [
    Effect::Formant,
    Effect::Tape,
    Effect::Ringmod,
    Effect::Freqshift,
    Effect::Transient,
    Effect::Multiband,
    Effect::Widener,
    Effect::Granular,
];

/// A mono sample played on key 60 as it is, or panned by `pan` percent.
fn instrument(samples: &[f32], pan: i32) -> (String, Vec<(String, Vec<u8>)>) {
    let (sfz, files) = signal_instrument(samples);
    (format!("{sfz} pan={pan}"), files)
}

/// An engine whose part 0, through `chain`, plays `samples` on key 60,
/// panned by `pan` percent.
fn rig(chain: Chain, samples: &[f32], pan: i32) -> Engine {
    let mut engine = engine_with(InstrumentKind::Sampler, chain);
    let (sfz, files) = instrument(samples, pan);
    load_sfz_unmeasured(&mut engine, 0, &sfz, &files);
    engine
}

/// Runs `samples` through part 0 with `effect` switched on with `settings`
/// on frame 0 (`None`: no effect), and returns `frames` frames of both
/// channels, in quanta of 128.
fn through(
    effect: Option<Effect>,
    settings: &[(&str, f64)],
    samples: &[f32],
    pan: i32,
    frames: usize,
) -> (Vec<f32>, Vec<f32>) {
    let mut engine = rig(
        effect.map_or(Chain::NONE, |e| Chain::NONE.with(e)),
        samples,
        pan,
    );
    let mut records: Vec<EventRecord> = settings
        .iter()
        .map(|&(name, value)| EventRecord::param(0, 0, id(name), value))
        .collect();
    if let Some(effect) = effect {
        let switch = id(&format!("{}.on", effect.name()));
        records.push(EventRecord::param(0, 0, switch, 1.0));
    }
    records.push(EventRecord::note_on(0, 0, 60, 1.0));
    push_all(&mut engine, &records);
    render(&mut engine, frames, 128)
}

fn db(ratio: f64) -> f64 {
    20.0 * ratio.log10()
}

/// The amplitude of the component of `samples` at `frequency` hertz, read
/// through a Hann window: a sine of amplitude `a` at an exact bin reads `a`.
fn amplitude(samples: &[f32], frequency: f64) -> f64 {
    let n = samples.len() as f64;
    let (mut re, mut im, mut window_sum) = (0.0, 0.0, 0.0);
    for (index, &sample) in samples.iter().enumerate() {
        let window = 0.5 - 0.5 * (core::f64::consts::TAU * index as f64 / n).cos();
        let phase = core::f64::consts::TAU * frequency * index as f64 / RATE;
        re += window * f64::from(sample) * phase.cos();
        im -= window * f64::from(sample) * phase.sin();
        window_sum += window;
    }
    2.0 * re.hypot(im) / window_sum
}

/// The gain of `effect` at `settings` for a sine of `frequency` hertz, in
/// decibels, over half a second of steady state.
fn gain_at(effect: Effect, settings: &[(&str, f64)], frequency: f64, amplitude: f64) -> f64 {
    let tone = sine(frequency, RATE, 60_000, amplitude);
    let window = 24_000..48_000;
    let (wet, _) = through(Some(effect), settings, &tone, 0, 48_000);
    let (dry, _) = through(None, &[], &tone, 0, 48_000);
    db(rms(&wet[window.clone()]) / rms(&dry[window]))
}

/// The curve the engine draws for `effect` of part 0 at `settings`.
fn curve_of(effect: Effect, settings: &[(&str, f64)], points: usize) -> Vec<[f32; 2]> {
    let mut engine = rig(Chain::NONE.with(effect), &[0.0; 4], 0);
    let records: Vec<EventRecord> = settings
        .iter()
        .map(|&(name, value)| EventRecord::param(0, 0, id(name), value))
        .collect();
    push_all(&mut engine, &records);
    render(&mut engine, 1, 1);
    let curve = engine.effect_curve(0, effect, points).unwrap();
    assert_eq!(curve.visual, effect.visual());
    curve.points
}

/// The `y` of `curve` at `x`, along straight lines between its points.
fn curve_at(points: &[[f32; 2]], x: f64) -> f64 {
    let x = x as f32;
    let next = points.iter().position(|point| point[0] >= x).unwrap();
    if next == 0 {
        return f64::from(points[0][1]);
    }
    let ([x0, y0], [x1, y1]) = (points[next - 1], points[next]);
    f64::from(y0 + (y1 - y0) * (x - x0) / (x1 - x0))
}

#[test]
fn the_added_effects_have_the_next_codes_and_bits() {
    for (offset, effect) in ADDED.into_iter().enumerate() {
        assert_eq!(effect.code(), 15 + offset as u32);
        assert_eq!(effect.bit(), 1 << (15 + offset));
        assert_eq!(Effect::from_code(effect.code()), Some(effect));
        assert_eq!(Effect::from_name(effect.name()), Some(effect));
        assert!(effect.is_part_effect() && !effect.is_master_effect());
        assert!(Effect::PART_ORDER.contains(&effect));
        let chain = Chain::NONE.with(effect);
        assert!(chain.has(effect));
        assert_eq!(chain.bits(), effect.bit());
        assert_eq!(Chain::from_bits(effect.bit()), Some(chain));
        assert_eq!(chain.without(effect), Chain::NONE);
    }
    // Codes 13 and 14 are the master bus's: no part has them.
    assert_eq!(Chain::from_bits(1 << 13), None);
    assert_eq!(Chain::from_bits(1 << 14), None);
    assert_eq!(Chain::from_bits(1 << 23), None);
    assert_eq!(Chain::ALL.bits(), Chain::ALL_BITS);
    assert_eq!(Chain::ALL_BITS, 0x007F_9FFF);
    // What a chain of 0.2.0 was is still the same bits.
    assert_eq!(Chain::FULL.bits(), 3);
    assert_eq!(
        Chain::from_bits(0x1FFF).unwrap().with(Effect::Delay).bits(),
        0x1FFF
    );
}

#[test]
fn a_part_runs_its_stages_in_the_documented_order() {
    let names: Vec<&str> = Effect::PART_ORDER.iter().map(|e| e.name()).collect();
    assert_eq!(
        names,
        [
            "highpass",
            "lowpass",
            "formant",
            "eq",
            "drive",
            "tape",
            "bitcrush",
            "ringmod",
            "freqshift",
            "transient",
            "compressor",
            "multiband",
            "chorus",
            "flanger",
            "phaser",
            "tremolo",
            "autopan",
            "widener",
            "delay",
            "granular",
            "reverb",
        ]
    );
}

/// Every effect's parameters come out of the description as JSON, tagged
/// with the effect and what is drawn for it, ranges and defaults inside the
/// units the documentation gives.
#[test]
fn the_added_effects_describe_their_parameters() {
    let engine = engine_with(InstrumentKind::Synth, Chain::ALL);
    let json = engine.params_json(0).unwrap();
    for effect in ADDED {
        let tag = format!(
            "\"effect\":\"{}\",\"visual\":\"{}\"",
            effect.name(),
            effect.visual().name()
        );
        let count = json.matches(&tag).count();
        assert!(count >= 4, "{effect:?}: {count}");
        let switch = format!("\"id\":\"{}.on\"", effect.name());
        assert!(json.contains(&switch), "{switch}");
    }
    assert_eq!(Visual::FrequencyMap.name(), "frequency_map");
    assert_eq!(Visual::GainEnvelope.name(), "gain_envelope");
    assert_eq!(Visual::WidthCurve.name(), "width_curve");
    for (name, default) in [
        (ids::FORMANT_VOWEL, 0.0),
        (ids::TAPE_DRIVE, 6.0),
        (ids::RINGMOD_FREQUENCY, 440.0),
        (ids::FREQSHIFT_SHIFT, 10.0),
        (ids::TRANSIENT_ATTACK_GAIN, 6.0),
        (ids::MULTIBAND_LOW_FREQ, 200.0),
        (ids::MULTIBAND_HIGH_FREQ, 2_000.0),
        (ids::WIDENER_WIDTH, 1.5),
        (ids::GRANULAR_POSITION, 0.25),
        (ids::GRANULAR_SIZE, 60.0),
    ] {
        let value = engine.param_value(0, name).unwrap();
        assert!((value - default).abs() < 1e-3, "{name}: {value}");
    }
}

/// An effect added to the chain with its switch off passes the sound as it
/// is, bit for bit.
#[test]
fn a_stage_that_is_off_changes_nothing() {
    let tone = sine(330.0, RATE, 20_000, 0.7);
    let (plain, _) = through(None, &[], &tone, 40, 12_000);
    for effect in ADDED {
        let mut engine = rig(Chain::NONE.with(effect), &tone, 40);
        push_all(&mut engine, &[EventRecord::note_on(0, 0, 60, 1.0)]);
        let (left, _) = render(&mut engine, 12_000, 128);
        assert_eq!(bits(&left), bits(&plain), "{effect:?}");
        assert_eq!(engine.effect_running(0, effect), Some(false));
    }
}

#[test]
fn each_added_effect_changes_the_sound_when_it_is_on() {
    let tone = sine(330.0, RATE, 20_000, 0.7);
    let (plain, _) = through(None, &[], &tone, 40, 12_000);
    // Settings that make the effect do something to a steady tone panned
    // to one side.
    let on: [(Effect, &[(&str, f64)]); 8] = [
        (Effect::Formant, &[(ids::FORMANT_VOWEL, 3.0)]),
        (Effect::Tape, &[(ids::TAPE_DRIVE, 24.0)]),
        (Effect::Ringmod, &[(ids::RINGMOD_FREQUENCY, 500.0)]),
        (Effect::Freqshift, &[(ids::FREQSHIFT_SHIFT, 80.0)]),
        (Effect::Transient, &[(ids::TRANSIENT_ATTACK_GAIN, 12.0)]),
        (
            Effect::Multiband,
            &[
                (ids::MULTIBAND_LOW_THRESHOLD, -40.0),
                (ids::MULTIBAND_LOW_RATIO, 10.0),
            ],
        ),
        (Effect::Widener, &[(ids::WIDENER_WIDTH, 0.0)]),
        (Effect::Granular, &[(ids::GRANULAR_MIX, 1.0)]),
    ];
    for (effect, settings) in on {
        let (left, right) = through(Some(effect), settings, &tone, 40, 12_000);
        assert!(
            left.iter().chain(&right).all(|sample| sample.is_finite()),
            "{effect:?}"
        );
        assert_ne!(bits(&left), bits(&plain), "{effect:?}");
    }
}

#[test]
fn the_formant_filter_follows_its_curve() {
    let settings = [(ids::FORMANT_VOWEL, 2.0), (ids::FORMANT_GAIN, 0.0)];
    let curve = curve_of(Effect::Formant, &settings, 512);
    // The vowel I: formants at 270, 2290 and 3010 Hz.
    let peak_at = |low: f64, high: f64| {
        curve
            .iter()
            .filter(|point| (low..high).contains(&f64::from(point[0])))
            .map(|point| f64::from(point[1]))
            .fold(f64::MIN, f64::max)
    };
    assert!(peak_at(200.0, 340.0) > peak_at(500.0, 1_500.0) + 10.0);
    assert!(peak_at(2_000.0, 3_300.0) > peak_at(5_000.0, 15_000.0) + 10.0);
    for frequency in [150.0, 270.0, 700.0, 2_290.0, 3_010.0, 8_000.0] {
        let measured = gain_at(Effect::Formant, &settings, frequency, 0.5);
        let drawn = curve_at(&curve, frequency);
        assert!(
            (measured - drawn).abs() < 0.8,
            "{frequency} Hz: measured {measured:.2} dB, drawn {drawn:.2} dB"
        );
    }
    // Moved up an octave, the formants go with it.
    let up = curve_of(
        Effect::Formant,
        &[(ids::FORMANT_VOWEL, 2.0), (ids::FORMANT_SHIFT, 12.0)],
        512,
    );
    assert!(curve_at(&up, 540.0) > curve_at(&up, 270.0) + 6.0);
}

#[test]
fn the_ring_modulator_replaces_a_tone_by_its_sum_and_difference() {
    let tone = sine(1_000.0, RATE, 60_000, 0.8);
    let settings = [(ids::RINGMOD_FREQUENCY, 300.0), (ids::RINGMOD_MIX, 1.0)];
    let window = 9_600..28_800;
    let (dry, _) = through(None, &[], &tone, 0, 30_000);
    let (wet, _) = through(Some(Effect::Ringmod), &settings, &tone, 0, 30_000);
    let reference = amplitude(&dry[window.clone()], 1_000.0);
    let low = amplitude(&wet[window.clone()], 700.0);
    let high = amplitude(&wet[window.clone()], 1_300.0);
    let left_over = amplitude(&wet[window], 1_000.0);
    assert!((low / reference - 0.5).abs() < 0.03, "{}", low / reference);
    assert!(
        (high / reference - 0.5).abs() < 0.03,
        "{}",
        high / reference
    );
    assert!(left_over / reference < 0.02, "{}", left_over / reference);
    // The curve is one cycle of the carrier.
    let curve = curve_of(Effect::Ringmod, &settings, 5);
    let y: Vec<f32> = curve.iter().map(|point| point[1]).collect();
    assert!(
        (y[0] - 1.0).abs() < 1e-6 && (y[2] + 1.0).abs() < 1e-6,
        "{y:?}"
    );
}

#[test]
fn the_frequency_shifter_moves_every_partial_by_the_same_hertz() {
    let tone = sine(1_000.0, RATE, 60_000, 0.8);
    let window = 9_600..28_800;
    let (dry, _) = through(None, &[], &tone, 0, 30_000);
    let reference = amplitude(&dry[window.clone()], 1_000.0);
    for shift in [100.0, -100.0] {
        let (wet, _) = through(
            Some(Effect::Freqshift),
            &[(ids::FREQSHIFT_SHIFT, shift)],
            &tone,
            0,
            30_000,
        );
        let moved = amplitude(&wet[window.clone()], 1_000.0 + shift);
        let kept = amplitude(&wet[window.clone()], 1_000.0);
        let image = amplitude(&wet[window.clone()], 1_000.0 - shift);
        assert!(
            (moved / reference - 1.0).abs() < 0.03,
            "{shift}: {}",
            moved / reference
        );
        assert!(kept / reference < 0.02, "{shift}: {}", kept / reference);
        assert!(image / reference < 0.02, "{shift}: {}", image / reference);
    }
    let curve = curve_of(Effect::Freqshift, &[(ids::FREQSHIFT_SHIFT, 100.0)], 64);
    assert!(
        curve
            .iter()
            .all(|&[x, y]| (y - (x + 100.0)).abs() < 1e-2 * x)
    );
}

#[test]
fn the_transient_shaper_changes_the_start_and_the_tail_apart() {
    // A hit that starts at once and dies away by 100 dB a second, quiet
    // enough that 12 dB more does not reach the master bus's limiter.
    let hit: Vec<f32> = (0..48_000)
        .map(|n| {
            let t = n as f64 / RATE;
            (0.2 * 10f64.powf(-100.0 * t / 20.0) * (core::f64::consts::TAU * 200.0 * t).sin())
                as f32
        })
        .collect();
    let (dry, _) = through(None, &[], &hit, 0, 30_000);
    let peak_of = |samples: &[f32], from: usize, to: usize| f64::from(peak(&samples[from..to]));
    let attack = [
        (ids::TRANSIENT_ATTACK_GAIN, 12.0),
        (ids::TRANSIENT_SUSTAIN_GAIN, 0.0),
    ];
    let (shaped, _) = through(Some(Effect::Transient), &attack, &hit, 0, 30_000);
    let raised = db(peak_of(&shaped, 0, 480) / peak_of(&dry, 0, 480));
    assert!(
        (raised - 12.0).abs() < 1.5,
        "the start is {raised:.2} dB louder"
    );
    let tail = |samples: &[f32]| rms(&samples[14_400..19_200]);
    let kept = db(tail(&shaped) / tail(&dry));
    assert!(kept.abs() < 2.0, "the tail moved by {kept:.2} dB");

    let sustain = [
        (ids::TRANSIENT_ATTACK_GAIN, 0.0),
        (ids::TRANSIENT_SUSTAIN_GAIN, 12.0),
    ];
    let (longer, _) = through(Some(Effect::Transient), &sustain, &hit, 0, 30_000);
    let lifted = db(tail(&longer) / tail(&dry));
    assert!(lifted > 6.0, "the tail is {lifted:.2} dB louder");
    let start = db(peak_of(&longer, 0, 480) / peak_of(&dry, 0, 480));
    assert!(start.abs() < 1.5, "the start moved by {start:.2} dB");

    // The curve: the gain over a hit that dies away.
    let curve = curve_of(Effect::Transient, &attack, 64);
    let loudest = curve.iter().map(|p| p[1]).fold(f32::MIN, f32::max);
    assert!((f64::from(loudest) - 12.0).abs() < 1.5, "{loudest}");
    assert!(f64::from(curve.last().unwrap()[1]).abs() < 1.0);
}

#[test]
fn the_multiband_compressor_turns_a_band_down_and_leaves_the_others() {
    let low_down = [
        (ids::MULTIBAND_LOW_THRESHOLD, -30.0),
        (ids::MULTIBAND_LOW_RATIO, 8.0),
        (ids::MULTIBAND_LOW_ATTACK, 0.5),
        (ids::MULTIBAND_LOW_RELEASE, 1_000.0),
        (ids::MULTIBAND_KNEE, 0.0),
        (ids::MULTIBAND_MID_THRESHOLD, 0.0),
        (ids::MULTIBAND_MID_RATIO, 1.0),
        (ids::MULTIBAND_HIGH_THRESHOLD, 0.0),
        (ids::MULTIBAND_HIGH_RATIO, 1.0),
    ];
    // A sine of 0.8 is at 0.4 after the sampler's level, -8 dBFS: 22 dB over
    // the threshold, of which a ratio of 8 lets an eighth through.
    let level = db(0.8 * f64::from(sampler_level()));
    let wanted = -(level + 30.0) * (1.0 - 1.0 / 8.0);
    let low = gain_at(Effect::Multiband, &low_down, 60.0, 0.8);
    assert!(
        (low - wanted).abs() < 1.5,
        "the low band is {low:.2} dB, not {wanted:.2}"
    );
    for frequency in [1_000.0, 8_000.0] {
        let gain = gain_at(Effect::Multiband, &low_down, frequency, 0.8);
        assert!(gain.abs() < 0.3, "{frequency} Hz is {gain:.2} dB");
    }
    // The curve: a steady full-scale sine's gain, low under the bass.
    let curve = curve_of(Effect::Multiband, &low_down, 256);
    assert!(curve_at(&curve, 60.0) < -20.0 && curve_at(&curve, 8_000.0).abs() < 0.3);
    // Make-up gain on its own lifts a band, and the curve draws it.
    let lifted = [
        (ids::MULTIBAND_LOW_THRESHOLD, 0.0),
        (ids::MULTIBAND_LOW_RATIO, 1.0),
        (ids::MULTIBAND_MID_THRESHOLD, 0.0),
        (ids::MULTIBAND_MID_RATIO, 1.0),
        (ids::MULTIBAND_HIGH_THRESHOLD, 0.0),
        (ids::MULTIBAND_HIGH_RATIO, 1.0),
        (ids::MULTIBAND_HIGH_MAKEUP, 6.0),
    ];
    let measured = gain_at(Effect::Multiband, &lifted, 10_000.0, 0.8);
    assert!((measured - 6.0).abs() < 0.4, "{measured:.2}");
    let curve = curve_of(Effect::Multiband, &lifted, 256);
    assert!((curve_at(&curve, 10_000.0) - 6.0).abs() < 0.4);
    assert!(curve_at(&curve, 100.0).abs() < 0.3);
}

/// With every threshold at 0 dB and no make-up, the three bands add up to
/// the signal at every level: the curve is flat.
#[test]
fn an_idle_multiband_compressor_is_a_flat_curve() {
    let idle = [
        (ids::MULTIBAND_LOW_THRESHOLD, 0.0),
        (ids::MULTIBAND_MID_THRESHOLD, 0.0),
        (ids::MULTIBAND_HIGH_THRESHOLD, 0.0),
        (ids::MULTIBAND_LOW_RATIO, 1.0),
        (ids::MULTIBAND_MID_RATIO, 1.0),
        (ids::MULTIBAND_HIGH_RATIO, 1.0),
    ];
    let curve = curve_of(Effect::Multiband, &idle, 128);
    assert!(curve.iter().all(|p| p[1].abs() < 0.05));
}

#[test]
fn the_widener_scales_the_side_and_leaves_the_mid() {
    // A tone panned to the right: the channels differ, the mid is what
    // they share.
    let tone = sine(440.0, RATE, 20_000, 0.7);
    let window = 4_000..12_000;
    let (dry_l, dry_r) = through(None, &[], &tone, 60, 12_000);
    for width in [0.0, 1.0, 2.0] {
        let (l, r) = through(
            Some(Effect::Widener),
            &[(ids::WIDENER_WIDTH, width)],
            &tone,
            60,
            12_000,
        );
        for frame in window.clone() {
            let (mid, side) = (
                0.5 * (f64::from(l[frame]) + f64::from(r[frame])),
                0.5 * (f64::from(l[frame]) - f64::from(r[frame])),
            );
            let (dry_mid, dry_side) = (
                0.5 * (f64::from(dry_l[frame]) + f64::from(dry_r[frame])),
                0.5 * (f64::from(dry_l[frame]) - f64::from(dry_r[frame])),
            );
            assert!((mid - dry_mid).abs() < 1e-5, "width {width}: the mid moved");
            assert!(
                (side - width * dry_side).abs() < 1e-5,
                "width {width}: the side"
            );
        }
    }
    // Bass mono: a low tone loses its side, a high one keeps it.
    let bass_mono = [
        (ids::WIDENER_WIDTH, 1.0),
        (ids::WIDENER_BASS_MONO, 1.0),
        (ids::WIDENER_BASS_FREQ, 300.0),
    ];
    let side_of = |frequency: f64, effect: Option<Effect>| {
        let tone = sine(frequency, RATE, 40_000, 0.7);
        let settings: &[(&str, f64)] = if effect.is_some() { &bass_mono } else { &[] };
        let (l, r) = through(effect, settings, &tone, 60, 30_000);
        let side: Vec<f32> = l.iter().zip(&r).map(|(l, r)| 0.5 * (l - r)).collect();
        rms(&side[10_000..30_000])
    };
    let low = db(side_of(60.0, Some(Effect::Widener)) / side_of(60.0, None));
    let high = db(side_of(4_000.0, Some(Effect::Widener)) / side_of(4_000.0, None));
    assert!(low < -30.0, "the side at 60 Hz is {low:.1} dB");
    assert!(high.abs() < 0.5, "the side at 4 kHz is {high:.1} dB");
    // The curve is the side's gain.
    let curve = curve_of(Effect::Widener, &bass_mono, 128);
    assert!(curve_at(&curve, 60.0) < 0.05 && (curve_at(&curve, 4_000.0) - 1.0).abs() < 0.01);
    let wide = curve_of(Effect::Widener, &[(ids::WIDENER_WIDTH, 1.7)], 8);
    assert!(wide.iter().all(|p| (p[1] - 1.7).abs() < 1e-5));
}

#[test]
fn the_tape_saturates_with_even_harmonics_and_delays_the_part() {
    let tone = sine(500.0, RATE, 60_000, 0.8);
    let window = 12_000..36_000;
    let dry_settings = [
        (ids::TAPE_DRIVE, 0.0),
        (ids::TAPE_ASYMMETRY, 0.0),
        (ids::TAPE_WOW, 0.0),
        (ids::TAPE_FLUTTER, 0.0),
    ];
    let bent_settings = [
        (ids::TAPE_DRIVE, 24.0),
        (ids::TAPE_ASYMMETRY, 0.3),
        (ids::TAPE_WOW, 0.0),
        (ids::TAPE_FLUTTER, 0.0),
    ];
    let (gentle, _) = through(Some(Effect::Tape), &dry_settings, &tone, 0, 40_000);
    let (bent, _) = through(Some(Effect::Tape), &bent_settings, &tone, 0, 40_000);
    let ratio = |samples: &[f32], harmonic: f64| {
        amplitude(&samples[window.clone()], 500.0 * harmonic)
            / amplitude(&samples[window.clone()], 500.0)
    };
    assert!(ratio(&gentle, 2.0) < 1e-3, "{}", ratio(&gentle, 2.0));
    assert!(ratio(&bent, 2.0) > 0.01, "{}", ratio(&bent, 2.0));
    assert!(ratio(&bent, 3.0) > 0.01, "{}", ratio(&bent, 3.0));

    // Where the engine says the part comes out late, an impulse does.
    let mut engine = rig(Chain::NONE.with(Effect::Tape), &impulse(), 0);
    assert_eq!(engine.part_latency_frames(0), Some(0));
    assert_eq!(engine.part_latency_frames(9), None);
    let records = [
        EventRecord::param(0, 0, id(ids::TAPE_ON), 1.0),
        EventRecord::param(0, 0, id(ids::TAPE_WOW), 0.0),
        EventRecord::param(0, 0, id(ids::TAPE_FLUTTER), 0.0),
        EventRecord::param(0, 0, id(ids::TAPE_DRIVE), 0.0),
        EventRecord::note_on(0, 0, 60, 1.0),
    ];
    push_all(&mut engine, &records);
    let (left, _) = render(&mut engine, 2_000, 128);
    let latency = engine.part_latency_frames(0).unwrap();
    let mut tape = TapeSaturation::<f32>::new();
    tape.prepare(&ProcessSpec {
        sample_rate: RATE,
        max_block_size: 512,
        num_channels: 2,
    });
    assert_eq!(latency, tape.latency_samples());
    assert!(latency > 300, "{latency}");
    let loudest = left
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
        .unwrap()
        .0;
    assert!(
        loudest.abs_diff(latency) <= 4,
        "the impulse is at {loudest}, not {latency}"
    );
    assert!(peak(&left[..latency - 40]) < 0.02 * peak(&left));
    // Switched off and faded, it is not late.
    engine.push(EventRecord::param(
        engine.frame() + 128,
        0,
        id(ids::TAPE_ON),
        0.0,
    ));
    render(&mut engine, 4_000, 128);
    assert_eq!(engine.part_latency_frames(0), Some(0));

    // The curve is the tape's bend.
    let curve = curve_of(Effect::Tape, &bent_settings, 33);
    let tape = TapeSaturation::<f32>::new()
        .with_drive_db(24.0)
        .with_asymmetry(0.3);
    for &[x, y] in &curve {
        assert!((f64::from(y) - tape.curve(f64::from(x))).abs() < 1e-5);
    }
}

/// One sample at full scale, in a short sample.
fn impulse() -> Vec<f32> {
    let mut samples = vec![0.0; 8];
    samples[0] = 1.0;
    samples
}

#[test]
fn the_granular_delay_plays_what_came_before_in_grains() {
    let settings = [
        (ids::GRANULAR_POSITION, 0.1),
        (ids::GRANULAR_SPRAY, 0.0),
        (ids::GRANULAR_SIZE, 20.0),
        (ids::GRANULAR_DENSITY, 100.0),
        (ids::GRANULAR_MIX, 1.0),
        (ids::GRANULAR_FEEDBACK, 0.0),
        (ids::GRANULAR_SPREAD, 0.0),
    ];
    let burst = noise(2_400, 0.8, 7);
    let (left, right) = through(Some(Effect::Granular), &settings, &burst, 0, 12_000);
    // Fully wet, nothing is heard before the grains reach back 100 ms.
    let before = peak(&left[..4_700]).max(peak(&right[..4_700]));
    assert!(before < 1e-4, "{before}");
    assert!(rms(&left[4_900..7_000]) > 0.02);
    // And a grain at its own pitch is the signal itself: 100 ms late.
    let (dry, _) = through(None, &[], &burst, 0, 12_000);
    let heard = rms(&left[4_900..7_000]);
    let wanted = rms(&dry[100..2_200]);
    assert!(
        (db(heard / wanted)).abs() < 3.0,
        "{:.2} dB",
        db(heard / wanted)
    );
    // One effect, one curve: the echoes at multiples of the position.
    let curve = curve_of(Effect::Granular, &settings, 8);
    assert!((curve[0][0] - 0.1).abs() < 1e-4 && (curve[0][1] - 1.0).abs() < 1e-6);
}

/// Each added effect, with its settings moving while it plays, gives the
/// same samples, bit for bit, in every quantum: the glides of the make-up
/// gains, of the formant filter's vowel, of the crossover and the others.
#[test]
fn every_added_effect_is_the_same_in_every_quantum_as_its_settings_move() {
    let sweeps: [(Effect, &[Sweep]); 8] = [
        (
            Effect::Formant,
            &[
                (3_001, ids::FORMANT_VOWEL, 3.5),
                (5_555, ids::FORMANT_SHIFT, -7.0),
                (9_000, ids::FORMANT_VOWEL, 0.2),
            ],
        ),
        (
            Effect::Tape,
            &[
                (3_001, ids::TAPE_DRIVE, 20.0),
                (5_555, ids::TAPE_WOW, 25.0),
                (7_000, ids::TAPE_FLUTTER_RATE, 20.0),
                (9_000, ids::TAPE_MIX, 0.4),
            ],
        ),
        (
            Effect::Ringmod,
            &[
                (3_001, ids::RINGMOD_FREQUENCY, 1_234.0),
                (5_555, ids::RINGMOD_SPREAD, 0.5),
                (9_000, ids::RINGMOD_MIX, 0.3),
            ],
        ),
        (
            Effect::Freqshift,
            &[
                (3_001, ids::FREQSHIFT_SHIFT, -321.0),
                (5_555, ids::FREQSHIFT_FEEDBACK, 0.6),
                (9_000, ids::FREQSHIFT_MIX, 0.5),
            ],
        ),
        (
            Effect::Transient,
            &[
                (3_001, ids::TRANSIENT_ATTACK_GAIN, -9.0),
                (5_555, ids::TRANSIENT_SUSTAIN_GAIN, 10.0),
                (9_000, ids::TRANSIENT_ATTACK_TIME, 90.0),
            ],
        ),
        (
            Effect::Multiband,
            &[
                (3_001, ids::MULTIBAND_LOW_MAKEUP, 9.0),
                (3_333, ids::MULTIBAND_MID_THRESHOLD, -40.0),
                (5_555, ids::MULTIBAND_LOW_FREQ, 640.0),
                (7_000, ids::MULTIBAND_HIGH_FREQ, 6_000.0),
                (9_000, ids::MULTIBAND_HIGH_MAKEUP, -6.0),
                (9_500, ids::MULTIBAND_KNEE, 18.0),
            ],
        ),
        (
            Effect::Widener,
            &[
                (3_001, ids::WIDENER_WIDTH, 0.3),
                (5_555, ids::WIDENER_BASS_MONO, 1.0),
                (7_000, ids::WIDENER_BASS_FREQ, 400.0),
                (9_000, ids::WIDENER_BASS_MONO, 0.0),
            ],
        ),
        (
            Effect::Granular,
            &[
                (3_001, ids::GRANULAR_PITCH, 7.0),
                (5_555, ids::GRANULAR_SPRAY, 0.2),
                (7_000, ids::GRANULAR_FEEDBACK, 0.7),
                (9_000, ids::GRANULAR_SIZE, 35.0),
            ],
        ),
    ];
    let source = noise(30_000, 0.8, 11);
    for (effect, sweep) in sweeps {
        let render_in = |quantum: usize| {
            let mut engine = rig(Chain::NONE.with(effect), &source, 55);
            let mut records = vec![
                EventRecord::note_on(0, 0, 60, 1.0),
                EventRecord::param(2_000, 0, id(&format!("{}.on", effect.name())), 1.0),
            ];
            for &(frame, name, value) in sweep {
                records.push(EventRecord::param(frame, 0, id(name), value));
            }
            push_all(&mut engine, &records);
            let (left, right) = render(&mut engine, 24_000, quantum);
            assert!(
                left.iter().chain(&right).all(|s| s.is_finite()),
                "{effect:?}"
            );
            (bits(&left), bits(&right))
        };
        let reference = render_in(1);
        for quantum in [7, 128, 512] {
            assert_eq!(
                render_in(quantum),
                reference,
                "{effect:?} in quanta of {quantum}"
            );
        }
    }
}

/// The vocoder has no stage: a part's chain has one signal, and a vocoder
/// needs a second, so it is not an effect of a part.
#[test]
fn there_is_no_vocoder_stage() {
    assert!(Effect::from_name("vocoder").is_none());
    assert!(Effect::ALL.iter().all(|effect| effect.name() != "vocoder"));
}
