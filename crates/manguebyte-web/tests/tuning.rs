//! A part plays in a tuning: equal divisions, named temperaments, Scala
//! scales with keyboard mappings, MTS messages, through the control calls
//! and through the bytes `js/engine.js` sends.

mod common;

use common::*;
use manguebyte_dsp::tuning::{Scale, Temperament, Tuning, TuningSettings};
use manguebyte_web::tune::{self, Reference, TuningMessageError, TuningSpec};
use manguebyte_web::{
    Chain, Engine, EngineError, EventRecord, InstrumentKind,
    ffi::{self, status},
};

fn equal(divisions: u32) -> Tuning {
    TuningSettings {
        scale: Scale::equal(divisions),
        ..TuningSettings::default()
    }
    .build()
    .unwrap()
}

/// 19-tone equal temperament with key 57 at 220 Hz: key 76, a 19-tone
/// octave up, sounds 440 Hz, which is what key 69 sounds in the usual
/// tuning.
fn nineteen_from_220() -> Tuning {
    TuningSettings {
        scale: Scale::equal(19),
        reference_key: 57,
        reference_hz: 220.0,
        ..TuningSettings::default()
    }
    .build()
    .unwrap()
}

/// How many frames `cents_between` reads of each sound.
const WINDOW: usize = 16_384;

/// The magnitude spectrum of the first [`WINDOW`] frames of `samples` on an
/// axis of cents from 80 Hz, a bin every two cents up to 6 kHz, with the
/// slow shape of the spectrum taken off, so that what is left is its
/// partials.
fn partials(samples: &[f32]) -> Vec<f64> {
    use manguebyte_dsp::fft::{Complex, RealFft};
    let window: Vec<f32> = (0..WINDOW)
        .map(|n| {
            let hann = 0.5 - 0.5 * (core::f64::consts::TAU * n as f64 / WINDOW as f64).cos();
            (hann * f64::from(samples[n])) as f32
        })
        .collect();
    let mut fft = RealFft::<f32>::new(WINDOW);
    let mut spectrum = vec![Complex::ZERO; fft.spectrum_len()];
    fft.forward(&window, &mut spectrum);
    let bins = (1_200.0 * (6_000.0f64 / 80.0).log2() / 2.0) as usize;
    let magnitude: Vec<f64> = (0..bins)
        .map(|bin| {
            let at = 80.0 * (2.0 * bin as f64 / 1_200.0).exp2() * WINDOW as f64 / RATE;
            let (low, fraction) = (at.floor() as usize, at.fract());
            let (a, b) = (
                f64::from(spectrum[low].norm()),
                f64::from(spectrum[low + 1].norm()),
            );
            (a + (b - a) * fraction).sqrt()
        })
        .collect();
    // Minus the mean over 600 cents either side.
    (0..bins)
        .map(|bin| {
            let from = bin.saturating_sub(300);
            let to = (bin + 300).min(bins);
            let mean = magnitude[from..to].iter().sum::<f64>() / (to - from) as f64;
            magnitude[bin] - mean
        })
        .collect()
}

/// How many cents higher `b` sounds than `a`, as far as the partials of the
/// two line up: the shift of one spectrum, on a log-frequency axis, that
/// makes it most like the other. Two notes of one instrument have the same
/// partials where they have the same pitch, whatever else differs.
fn cents_between(a: &[f32], b: &[f32]) -> f64 {
    let (a, b) = (partials(a), partials(b));
    let correlation = |shift: i32| -> f64 {
        let pairs = (0..a.len() as i32).filter_map(|bin| {
            let other = bin + shift;
            (0..b.len() as i32)
                .contains(&other)
                .then(|| a[bin as usize] * b[other as usize])
        });
        pairs.sum::<f64>()
    };
    // Shifts of up to 1 500 cents either way, 2 cents a step.
    let scores: Vec<(i32, f64)> = (-750..=750)
        .map(|shift| (shift, correlation(shift)))
        .collect();
    let (best, _) = scores
        .iter()
        .copied()
        .max_by(|x, y| x.1.total_cmp(&y.1))
        .unwrap();
    let (before, at, after) = (
        correlation(best - 1),
        correlation(best),
        correlation(best + 1),
    );
    let offset = 0.5 * (before - after) / (before - 2.0 * at + after);
    2.0 * (f64::from(best) + offset)
}

/// Plays `key` on a part of `kind`, tuned to `tuning` if it is given, and
/// returns what comes out once the note has settled.
fn played(kind: InstrumentKind, tuning: Option<&Tuning>, key: u8) -> Vec<f32> {
    let mut engine = engine_with(kind, Chain::NONE);
    if kind.is_sampler() {
        let (sfz, files) = tone_instrument();
        load_sfz_unmeasured(&mut engine, 0, &sfz, &files);
    }
    if let Some(tuning) = tuning {
        engine.set_tuning(0, tuning).unwrap();
    }
    push_all(&mut engine, &[EventRecord::note_on(0, 0, key, 0.9)]);
    let (left, _) = render(&mut engine, 22_500, 128);
    assert!(peak(&left[6_000..]) > 1e-3, "{kind:?} key {key} is silent");
    left[6_000..].to_vec()
}

#[test]
fn every_pitched_instrument_plays_in_the_tuning() {
    let tuning = nineteen_from_220();
    let kinds = [
        InstrumentKind::Synth,
        InstrumentKind::Plucked,
        InstrumentKind::Fm,
        InstrumentKind::Organ,
        InstrumentKind::KickBass,
        InstrumentKind::Acid,
        InstrumentKind::Poly,
        InstrumentKind::Bowed,
        InstrumentKind::Wind,
        InstrumentKind::Choir,
        InstrumentKind::Sampler,
        InstrumentKind::SamplerKit,
        InstrumentKind::Mallet,
    ];
    for kind in kinds {
        assert!(kind.is_tunable(), "{kind:?}");
        // 76 in 19 equal steps to the octave from 220 Hz is 440 Hz: what key
        // 69 plays in the usual tuning, and 95, two octaves up from 57, 880 Hz.
        for (tuned, usual) in [(76, 69), (95, 81)] {
            let wanted = played(kind, None, usual);
            let heard = played(kind, Some(&tuning), tuned);
            let cents = cents_between(&wanted, &heard);
            assert!(
                cents.abs() < 15.0,
                "{kind:?}: key {tuned} is {cents:.1} cents from key {usual} of the usual tuning"
            );
        }
        // And in the usual tuning key 76 is a fifth above what it is here.
        let usual = played(kind, None, 76);
        let nineteen = played(kind, Some(&tuning), 76);
        let expected = 1_200.0 * (440.0 / Tuning::default().key_frequency(76)).log2();
        let cents = cents_between(&usual, &nineteen);
        assert!(
            (cents - expected).abs() < 30.0,
            "{kind:?}: {cents:.1} cents from the usual tuning's key 76, not {expected:.1}"
        );
    }
}

#[test]
fn drums_have_no_tuning() {
    for kind in [
        InstrumentKind::Drums,
        InstrumentKind::AnalogKit,
        InstrumentKind::DrumKit,
    ] {
        assert!(!kind.is_tunable());
        let mut engine = engine_with(kind, Chain::NONE);
        assert_eq!(
            engine.set_tuning(0, &equal(19)),
            Err(EngineError::NotTunable(0))
        );
        assert_eq!(engine.part_tuning(0), Some(&Tuning::default()));
    }
    let mut engine = engine();
    assert_eq!(
        engine.set_tuning(4, &equal(19)),
        Err(EngineError::NoSuchPart(4))
    );
    assert_eq!(engine.part_tuning(4), None);
    assert_eq!(engine.key_frequency(4, 69), None);
}

#[test]
fn a_part_keeps_its_tuning_when_it_is_given_another_instrument_and_loses_it_when_made_again() {
    let mut engine = engine_with(InstrumentKind::Synth, Chain::NONE);
    let tuning = nineteen_from_220();
    engine.set_tuning(0, &tuning).unwrap();
    assert!((engine.key_frequency(0, 76).unwrap() - 440.0).abs() < 1e-9);
    engine.set_instrument(0, InstrumentKind::Plucked).unwrap();
    assert_eq!(engine.part_tuning(0), Some(&tuning));
    push_all(&mut engine, &[EventRecord::note_on(0, 0, 76, 0.9)]);
    let (left, _) = render(&mut engine, 26_000, 128);
    let wanted = played(InstrumentKind::Plucked, None, 69);
    let cents = cents_between(&wanted, &left[6_000..]);
    assert!(cents.abs() < 15.0, "{cents}");
    // Through the drums and back: the tuning waits.
    engine.set_instrument(0, InstrumentKind::Drums).unwrap();
    assert_eq!(engine.part_tuning(0), Some(&tuning));
    engine.set_instrument(0, InstrumentKind::Synth).unwrap();
    let now = engine.frame();
    push_all(&mut engine, &[EventRecord::note_on(now, 0, 76, 0.9)]);
    let (left, _) = render(&mut engine, 26_000, 128);
    let wanted = played(InstrumentKind::Synth, None, 69);
    let cents = cents_between(&wanted, &left[6_000..]);
    assert!(cents.abs() < 15.0, "{cents}");
    // Made again over itself, it is in the usual tuning.
    engine.create_part(0, InstrumentKind::Synth).unwrap();
    assert_eq!(engine.part_tuning(0), Some(&Tuning::default()));
}

#[test]
fn a_note_that_sounds_keeps_its_pitch_when_the_tuning_changes() {
    let mut engine = engine_with(InstrumentKind::Synth, Chain::NONE);
    push_all(&mut engine, &[EventRecord::note_on(0, 0, 69, 0.9)]);
    let (before, _) = render(&mut engine, 26_000, 128);
    engine.set_tuning(0, &equal(24)).unwrap();
    let (after, _) = render(&mut engine, 26_000, 128);
    // Still the note it was: the new tuning has 24 keys to the octave, and
    // key 69 would sound 440 Hz in it too, so look at what a note struck
    // now does: key 70 is a quarter tone up, not a semitone.
    let cents = cents_between(&before[6_000..], &after[6_000..]);
    assert!(cents.abs() < 8.0, "{cents}");
    let now = engine.frame();
    push_all(
        &mut engine,
        &[
            EventRecord::choke(now, 0),
            EventRecord::note_on(now + 1, 0, 81, 0.9),
        ],
    );
    let (struck, _) = render(&mut engine, 26_000, 128);
    // Key 81 is an octave up in 24 divisions, 12 keys on, but not in 12:
    // 24 keys an octave put it half an octave up from key 69.
    let usual = played(InstrumentKind::Synth, None, 69);
    let cents = cents_between(&usual, &struck[6_000..]);
    assert!((cents - 600.0).abs() < 30.0, "{cents}");
}

#[test]
fn a_key_a_mapping_leaves_out_does_not_sound() {
    // A scale of one step of 100 cents to the "octave" of two, played on
    // every other key: the keyboard mapping leaves the odd keys out.
    let scl = b"! a\nhalf\n 1\n 1200.0\n";
    let kbm = b"2\n0\n127\n60\n60\n261.625565\n1\n0\nx\n";
    let bytes = TuningSpec::Scala {
        scl,
        kbm: Some(kbm),
    }
    .encode(Reference::default());
    let tuning = tune::decode(&bytes, &Tuning::default()).unwrap();
    assert!(tuning.is_mapped(60) && !tuning.is_mapped(61));
    for kind in [
        InstrumentKind::Synth,
        InstrumentKind::Plucked,
        InstrumentKind::Sampler,
    ] {
        let mut engine = engine_with(kind, Chain::NONE);
        if kind.is_sampler() {
            let (sfz, files) = tone_instrument();
            load_sfz_unmeasured(&mut engine, 0, &sfz, &files);
        }
        engine.set_tuning(0, &tuning).unwrap();
        push_all(
            &mut engine,
            &[
                EventRecord::note_on(0, 0, 61, 0.9),
                EventRecord::note_on(0, 0, 62, 0.9),
            ],
        );
        let (left, _) = render(&mut engine, 6_000, 128);
        assert!(peak(&left) > 1e-3, "{kind:?}: key 62 is mapped");
        assert_eq!(engine.active_voices(0), Some(1));
    }
    // Only the unmapped key: silence.
    let mut engine = engine_with(InstrumentKind::Synth, Chain::NONE);
    engine.set_tuning(0, &tuning).unwrap();
    push_all(&mut engine, &[EventRecord::note_on(0, 0, 61, 0.9)]);
    let (left, right) = render(&mut engine, 6_000, 128);
    assert_eq!(peak(&left).max(peak(&right)), 0.0);
}

#[test]
fn the_equal_divisions_the_temperaments_and_the_reference_come_out_in_hertz() {
    let engine_of = |tuning: &Tuning| {
        let mut engine = engine_with(InstrumentKind::Synth, Chain::NONE);
        engine.set_tuning(0, tuning).unwrap();
        engine
    };
    // 31 divisions: 31 keys an octave.
    let engine = engine_of(&equal(31));
    assert!((engine.key_frequency(0, 69 + 31).unwrap() - 880.0).abs() < 1e-9);
    assert!((engine.key_frequency(0, 69).unwrap() - 440.0).abs() < 1e-9);
    // Baroque pitch, transposed and detuned.
    let settings = TuningSettings {
        reference_hz: 415.0,
        transpose: 2,
        detune_cents: -10.0,
        ..TuningSettings::default()
    };
    let tuning = settings.build().unwrap();
    let engine = engine_of(&tuning);
    let expected = 415.0 * ((2.0_f64) / 12.0 - 10.0 / 1_200.0).exp2();
    assert!((engine.key_frequency(0, 69).unwrap() - expected).abs() < 1e-6);
    // Pythagorean: the fifth above C is a pure 3/2.
    let pythagorean = TuningSettings {
        scale: Scale::Temperament {
            temperament: Temperament::pythagorean(),
            key: 0,
        },
        ..TuningSettings::default()
    }
    .build()
    .unwrap();
    let engine = engine_of(&pythagorean);
    let ratio = engine.key_frequency(0, 67).unwrap() / engine.key_frequency(0, 60).unwrap();
    assert!((ratio - 1.5).abs() < 1e-9, "{ratio}");
}

#[test]
fn the_message_a_page_sends_makes_the_tuning_it_describes() {
    let usual = Tuning::default();
    let octave = |bytes: Vec<u8>| tune::decode(&bytes, &usual).unwrap();
    // The default.
    assert_eq!(
        octave(TuningSpec::Default.encode(Reference::default())),
        usual
    );
    assert_eq!(tune::decode(&[0], &equal(19)).unwrap(), usual);
    // Equal divisions of the octave and of the tritave.
    let tuning = octave(
        TuningSpec::Equal {
            divisions: 19,
            period_cents: 1_200.0,
        }
        .encode(Reference::default()),
    );
    assert_eq!(tuning, equal(19));
    let bohlen = octave(
        TuningSpec::Equal {
            divisions: 13,
            period_cents: 1_901.955,
        }
        .encode(Reference {
            key: 60,
            hz: 261.6,
            transpose: -1,
            detune_cents: 5.0,
        }),
    );
    let expected = TuningSettings {
        scale: Scale::Equal {
            divisions: 13,
            period_cents: 1_901.955,
        },
        reference_key: 60,
        reference_hz: 261.6,
        transpose: -1,
        detune_cents: 5.0,
        ..TuningSettings::default()
    }
    .build()
    .unwrap();
    assert_eq!(bohlen, expected);
    // Every named temperament, on a root.
    for (index, name) in tune::TEMPERAMENTS.iter().enumerate() {
        for key in [0u8, 2, 11] {
            let tuning = octave(
                TuningSpec::Temperament {
                    temperament: index as u8,
                    key,
                }
                .encode(Reference::default()),
            );
            let temperament = match *name {
                "equal" => Temperament::equal(),
                "pythagorean" => Temperament::pythagorean(),
                "quarter_comma_meantone" => Temperament::quarter_comma_meantone(),
                "werckmeister_iii" => Temperament::werckmeister_iii(),
                "kirnberger_iii" => Temperament::kirnberger_iii(),
                "vallotti" => Temperament::vallotti(),
                "young" => Temperament::young(),
                _ => Temperament::just(),
            };
            let expected = TuningSettings {
                scale: Scale::Temperament { temperament, key },
                ..TuningSettings::default()
            }
            .build()
            .unwrap();
            assert_eq!(tuning, expected, "{name} on {key}");
        }
    }
    // A Scala scale with no mapping: degree 0 on key 60, at the reference.
    let scl = b"! just\nthe major scale\n 7\n 9/8\n 5/4\n 4/3\n 3/2\n 5/3\n 15/8\n 2/1\n";
    let tuning = octave(TuningSpec::Scala { scl, kbm: None }.encode(Reference {
        key: 69,
        hz: 440.0,
        ..Reference::default()
    }));
    let fifth = tuning.key_frequency(64) / tuning.key_frequency(60);
    assert!((fifth - 1.5).abs() < 1e-9, "{fifth}");
}

#[test]
fn an_mts_message_changes_the_tuning_the_part_has() {
    // Key 69 to semitone 69 and half a semitone: 50 cents sharp.
    let sysex = [
        0xF0, 0x7F, 0x7F, 0x08, 0x02, 0x00, 0x01, 69, 69, 0x40, 0x00, 0xF7,
    ];
    let bytes = TuningSpec::Mts(&sysex).encode(Reference::default());
    let from_usual = tune::decode(&bytes, &Tuning::default()).unwrap();
    assert!((from_usual.key_frequency(69) - 440.0 * (0.5_f64 / 12.0).exp2()).abs() < 1e-9);
    assert_eq!(
        from_usual.key_frequency(70),
        Tuning::default().key_frequency(70)
    );
    // On a tuning of 19 steps, the other keys stay what they were.
    let on_nineteen = tune::decode(&bytes, &equal(19)).unwrap();
    assert_eq!(on_nineteen.key_frequency(70), equal(19).key_frequency(70));
    assert!((on_nineteen.key_frequency(69) - from_usual.key_frequency(69)).abs() < 1e-9);
}

#[test]
fn a_message_that_is_not_a_tuning_is_refused_and_says_why() {
    let usual = Tuning::default();
    let good = TuningSpec::Equal {
        divisions: 12,
        period_cents: 1_200.0,
    }
    .encode(Reference::default());
    assert_eq!(tune::decode(&[], &usual), Err(TuningMessageError::Short));
    assert_eq!(
        tune::decode(&good[..39], &usual),
        Err(TuningMessageError::Short)
    );
    let mut bad = good.clone();
    bad[0] = 9;
    assert_eq!(tune::decode(&bad, &usual), Err(TuningMessageError::Kind(9)));
    let mut bad = TuningSpec::Temperament {
        temperament: 8,
        key: 0,
    }
    .encode(Reference::default());
    assert_eq!(
        tune::decode(&bad, &usual),
        Err(TuningMessageError::Temperament(8))
    );
    bad[1] = 3;
    bad[2] = 12;
    assert!(matches!(
        tune::decode(&bad, &usual),
        Err(TuningMessageError::Build(_))
    ));
    let zero = TuningSpec::Equal {
        divisions: 0,
        period_cents: 1_200.0,
    }
    .encode(Reference::default());
    assert!(matches!(
        tune::decode(&zero, &usual),
        Err(TuningMessageError::Build(_))
    ));
    let hostile = TuningSpec::Equal {
        divisions: 12,
        period_cents: 1_200.0,
    }
    .encode(Reference {
        hz: f64::NAN,
        ..Reference::default()
    });
    assert!(matches!(
        tune::decode(&hostile, &usual),
        Err(TuningMessageError::Build(_))
    ));
    let silent = TuningSpec::Equal {
        divisions: 12,
        period_cents: 1_200.0,
    }
    .encode(Reference {
        key: 200,
        ..Reference::default()
    });
    assert!(matches!(
        tune::decode(&silent, &usual),
        Err(TuningMessageError::Build(_))
    ));
    let scala = TuningSpec::Scala {
        scl: b"not a scale",
        kbm: None,
    }
    .encode(Reference::default());
    let Err(TuningMessageError::Text(text)) = tune::decode(&scala, &usual) else {
        panic!("a scale that is not one");
    };
    assert!(text.starts_with(".scl"), "{text}");
    let scala = TuningSpec::Scala {
        scl: b"! a\nx\n 1\n 2/1\n",
        kbm: Some(b"nonsense"),
    }
    .encode(Reference::default());
    let Err(TuningMessageError::Text(text)) = tune::decode(&scala, &usual) else {
        panic!("a mapping that is not one");
    };
    assert!(text.starts_with(".kbm"), "{text}");
    let mut lengths = TuningSpec::Scala {
        scl: b"! a\nx\n 1\n 2/1\n",
        kbm: None,
    }
    .encode(Reference::default());
    lengths.pop();
    assert_eq!(
        tune::decode(&lengths, &usual),
        Err(TuningMessageError::Lengths)
    );
    let mts = TuningSpec::Mts(&[0xF0, 1, 2, 3, 0xF7]).encode(Reference::default());
    assert!(matches!(
        tune::decode(&mts, &usual),
        Err(TuningMessageError::Text(_))
    ));
    let large = vec![1u8; tune::MAX_BYTES + 1];
    assert_eq!(
        tune::decode(&large, &usual),
        Err(TuningMessageError::TooLarge)
    );
    // Nothing hostile panics: every prefix and every byte flipped.
    for cut in 0..good.len() {
        let _ = tune::decode(&good[..cut], &usual);
    }
    for at in 0..good.len() {
        for value in [0u8, 1, 0x7F, 0x80, 0xFF] {
            let mut mangled = good.clone();
            mangled[at] = value;
            let _ = tune::decode(&mangled, &usual);
        }
    }
}

/// An engine behind the WebAssembly exports, called natively.
///
/// # Safety
///
/// The pointer is live until `ffi::mb_engine_free`.
unsafe fn exports() -> *mut ffi::WebEngine {
    ffi::mb_engine_new(RATE, 512, 8, 256, 64)
}

#[test]
fn the_exports_set_a_tuning_and_report_what_went_wrong() {
    // SAFETY: `engine` is live until it is freed at the end, and nothing
    // else uses it; `input` is written within the room `mb_input_ptr` made.
    unsafe {
        let engine = exports();
        assert_eq!(ffi::mb_abi_version(), 2);
        assert_eq!(ffi::mb_abi_revision(), ffi::ABI_REVISION);
        assert_eq!(
            ffi::mb_create_part(engine, 0, InstrumentKind::Synth.code(), 0),
            0
        );
        assert_eq!(
            ffi::mb_create_part(engine, 1, InstrumentKind::Drums.code(), 0),
            0
        );
        let set = |part: u32, bytes: &[u8]| {
            let input = ffi::mb_input_ptr(engine, bytes.len() as u32);
            core::slice::from_raw_parts_mut(input, bytes.len()).copy_from_slice(bytes);
            ffi::mb_set_tuning(engine, part, bytes.len() as u32)
        };
        let nineteen = TuningSpec::Equal {
            divisions: 19,
            period_cents: 1_200.0,
        }
        .encode(Reference::default());
        assert_eq!(set(0, &nineteen), status::OK);
        assert!((ffi::mb_key_frequency(engine, 0, 69 + 19) - 880.0).abs() < 1e-9);
        assert!((ffi::mb_key_frequency(engine, 1, 69) - 440.0).abs() < 1e-9);
        assert!(ffi::mb_key_frequency(engine, 5, 69).is_nan());
        assert!(ffi::mb_key_frequency(engine, 0, 128).is_nan());
        assert_eq!(set(1, &nineteen), status::NOT_TUNABLE);
        assert_eq!(set(7, &nineteen), status::NO_SUCH_PART);
        assert_eq!(set(70_000, &nineteen), status::BAD_PART);
        assert_eq!(set(0, &[7; 40]), status::BAD_TUNING);
        let text = ffi::mb_text_ptr(engine);
        let length = ffi::mb_text_len(engine) as usize;
        assert_eq!(
            core::str::from_utf8(core::slice::from_raw_parts(text, length)).unwrap(),
            "7 is not a kind of tuning"
        );
        // The tuning is still the 19-tone one.
        assert!((ffi::mb_key_frequency(engine, 0, 69 + 19) - 880.0).abs() < 1e-9);
        // More bytes than were written.
        ffi::mb_input_ptr(engine, 4);
        assert_eq!(ffi::mb_set_tuning(engine, 0, 5), status::BAD_INPUT);
        // The default, again.
        assert_eq!(set(0, &[0]), status::OK);
        assert!((ffi::mb_key_frequency(engine, 0, 69 + 12) - 880.0).abs() < 1e-9);
        // The latency of a part without a tape.
        assert_eq!(ffi::mb_part_latency_frames(engine, 0), 0);
        assert_eq!(ffi::mb_part_latency_frames(engine, 9), status::NO_SUCH_PART);
        ffi::mb_engine_free(engine);
    }
}

#[test]
fn the_tuning_is_the_same_in_every_quantum() {
    let render_in = |quantum: usize| {
        let mut engine: Engine = engine_with(InstrumentKind::Poly, Chain::FULL);
        engine.set_tuning(0, &nineteen_from_220()).unwrap();
        let records: Vec<EventRecord> = (0..8)
            .map(|step| EventRecord::note_on(500 + step * 1_100, 0, 50 + step as u8 * 3, 0.8))
            .collect();
        push_all(&mut engine, &records);
        let (left, right) = render(&mut engine, 12_000, quantum);
        (bits(&left), bits(&right))
    };
    let reference = render_in(1);
    for quantum in [64, 333, 512] {
        assert_eq!(render_in(quantum), reference, "quanta of {quantum}");
    }
}

/// The messages `js/engine.js` writes (`encodeTuning`) are the ones this
/// side writes and reads: the same bytes, from `js/tests/fixtures`.
#[test]
fn the_golden_messages_are_what_both_sides_write() {
    let golden = include_str!("../js/tests/fixtures/tuning-golden.hex");
    let scl: &[u8] = b"! a\nx\n 1\n 2/1\n";
    let kbm: &[u8] = b"2\n0\n127\n60\n60\n261.625565\n1\n0\nx\n";
    let sysex = [
        0xF0, 0x7F, 0x7F, 0x08, 0x02, 0x00, 0x01, 69, 69, 0x40, 0x00, 0xF7,
    ];
    let written: Vec<(&str, Vec<u8>)> = vec![
        (
            "equal_19",
            TuningSpec::Equal {
                divisions: 19,
                period_cents: 1_200.0,
            }
            .encode(Reference::default()),
        ),
        (
            "equal_13_tritave",
            TuningSpec::Equal {
                divisions: 13,
                period_cents: 1_901.955,
            }
            .encode(Reference {
                key: 60,
                hz: 261.6,
                transpose: -1,
                detune_cents: 5.0,
            }),
        ),
        (
            "werckmeister_iii_on_d_at_415",
            TuningSpec::Temperament {
                temperament: 3,
                key: 2,
            }
            .encode(Reference {
                hz: 415.0,
                ..Reference::default()
            }),
        ),
        (
            "scala_with_mapping",
            TuningSpec::Scala {
                scl,
                kbm: Some(kbm),
            }
            .encode(Reference::default()),
        ),
        (
            "scala_alone",
            TuningSpec::Scala { scl, kbm: None }.encode(Reference::default()),
        ),
        ("mts", TuningSpec::Mts(&sysex).encode(Reference::default())),
    ];
    let mut seen = 0;
    for line in golden
        .lines()
        .filter(|line| !line.starts_with('#') && !line.is_empty())
    {
        let (name, hex) = line.split_once(' ').unwrap();
        let bytes: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
            .collect();
        seen += 1;
        if name == "default" {
            assert_eq!(bytes, [0]);
            assert_eq!(tune::decode(&bytes, &equal(19)).unwrap(), Tuning::default());
            continue;
        }
        let (_, ours) = written.iter().find(|(own, _)| *own == name).unwrap();
        assert_eq!(&bytes, ours, "{name}");
        assert!(tune::decode(&bytes, &Tuning::default()).is_ok(), "{name}");
    }
    assert_eq!(seen, written.len() + 1);
}
