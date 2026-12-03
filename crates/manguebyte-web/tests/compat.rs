//! Old sessions render bit for bit as they did.
//!
//! Sessions that use only what the engine had in 0.2.0 (its instruments, its
//! thirteen part effects, the master bus, an SFZ instrument) are rendered and
//! their samples hashed. The hashes below were taken from the engine at
//! commit 44da4f1, before the effects, tunings and controllers added after
//! 0.2.0, so a change to any sample of any of these sessions fails here.
//!
//! The engine uses the platform's mathematics, whose last bits differ between
//! systems, so the hashes are checked on x86-64 Linux alone.

mod common;

use common::*;
use manguebyte_web::{Chain, Engine, EventRecord, InstrumentKind, ids};

/// Every stage a part's chain had in 0.2.0: bits 0 to 12.
const CHAIN_0_2: u32 = 0x1FFF;

/// FNV-1a, 64 bits.
struct Hash(u64);

impl Hash {
    fn new() -> Self {
        Self(0xCBF2_9CE4_8422_2325)
    }

    fn bytes(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01B3);
        }
    }

    fn samples(&mut self, left: &[f32], right: &[f32]) {
        for sample in left.iter().chain(right) {
            self.bytes(&sample.to_bits().to_le_bytes());
        }
    }
}

/// Renders `frames` frames in quanta of changing sizes and hashes them.
fn hash(engine: &mut Engine, frames: usize) -> u64 {
    let mut hash = Hash::new();
    let (left, right) = render(engine, frames, 331);
    assert!(
        peak(&left).max(peak(&right)) > 1e-3,
        "the session is silent"
    );
    hash.samples(&left, &right);
    hash.0
}

/// A phrase on `part`: chords, accents, a slide, a cancel, a choke and an
/// all-notes-off.
fn phrase(part: u16) -> Vec<EventRecord> {
    let mut records = Vec::new();
    for step in 0..10u64 {
        let at = 40 + step * 1_900;
        let key = [48u8, 36, 55, 38, 60, 42, 64, 46, 67, 49][step as usize];
        records.push(EventRecord::note_on(at, part, key, 0.85).with_accent(step % 3 == 1));
        records.push(EventRecord::note_on(at + 7, part, key + 7, 0.5));
        records.push(EventRecord::note_off(at + 2_100, part, key));
        records.push(EventRecord::note_off(at + 1_500, part, key + 7));
    }
    records.push(EventRecord::cancel(9_300, part));
    records.push(EventRecord::note_on(9_300, part, 52, 0.9));
    records.push(EventRecord::choke(15_000, part));
    records.push(EventRecord::note_on(15_100, part, 57, 0.9));
    records.push(EventRecord::all_notes_off(21_000, part));
    records
}

/// Each effect of 0.2.0 on one part, switched and swept while notes play.
fn effects(chain: Chain) -> u64 {
    let mut engine = engine_with(InstrumentKind::Synth, chain);
    push_all(&mut engine, &phrase(0));
    let mut records = Vec::new();
    for (step, name) in [
        ids::HIGHPASS_ON,
        ids::EQ_ON,
        ids::DRIVE_ON,
        ids::BITCRUSH_ON,
        ids::COMPRESSOR_ON,
        ids::CHORUS_ON,
        ids::FLANGER_ON,
        ids::PHASER_ON,
        ids::TREMOLO_ON,
        ids::AUTOPAN_ON,
        ids::DELAY_ON,
    ]
    .into_iter()
    .enumerate()
    {
        let at = 500 + step as u64 * 1_100;
        records.push(EventRecord::param(at, 0, id(name), 1.0));
        records.push(EventRecord::param(at + 7_000, 0, id(name), 0.0));
        records.push(EventRecord::param(at + 9_000, 0, id(name), 1.0));
    }
    for (at, name, value) in [
        (300, ids::LOWPASS_CUTOFF, 2_400.0),
        (301, ids::LOWPASS_RESONANCE, 0.4),
        (302, ids::SEND, 0.3),
        (4_000, ids::EQ_LOW_GAIN, 6.0),
        (4_001, ids::EQ_MID_FREQ, 2_000.0),
        (4_500, ids::DRIVE_SHAPE, 4.0),
        (5_000, ids::BITCRUSH_BITS, 6.0),
        (5_001, ids::BITCRUSH_RATE, 11_000.0),
        (6_000, ids::COMPRESSOR_MIX, 0.6),
        (6_001, ids::COMPRESSOR_MAKEUP, 6.0),
        (7_000, ids::CHORUS_VOICES, 5.0),
        (8_000, ids::FLANGER_FEEDBACK, -0.6),
        (9_000, ids::PHASER_STAGES, 8.0),
        (10_000, ids::TREMOLO_SHAPE, 2.0),
        (10_001, ids::TREMOLO_SYNC, 0.25),
        (11_000, ids::AUTOPAN_RATE, 3.0),
        (12_000, ids::DELAY_TIME, 0.11),
        (12_001, ids::DELAY_PINGPONG, 0.7),
        (13_000, ids::REVERB_MIX, 0.4),
        (14_000, ids::GAIN, -6.0),
        (14_001, ids::PAN, 0.3),
        (15_000, ids::MASTER_TEMPO, 133.0),
        (15_001, ids::GLUE_ON, 1.0),
        (15_002, ids::GLUE_THRESHOLD, -24.0),
        (16_000, ids::MASTER_REVERB_SIZE, 0.9),
        (16_001, ids::LIMITER_CEILING, -3.0),
    ] {
        records.push(EventRecord::param(at, 0, id(name), value));
    }
    push_all(&mut engine, &records);
    hash(&mut engine, 40_000)
}

/// Every instrument of 0.2.0 but the samplers, one after another through a
/// short chain.
fn instruments() -> Vec<u64> {
    [
        InstrumentKind::Synth,
        InstrumentKind::Drums,
        InstrumentKind::Plucked,
        InstrumentKind::Fm,
        InstrumentKind::Organ,
        InstrumentKind::AnalogKit,
        InstrumentKind::KickBass,
        InstrumentKind::Acid,
        InstrumentKind::DrumKit,
        InstrumentKind::Poly,
        InstrumentKind::Mallet,
        InstrumentKind::Bowed,
        InstrumentKind::Wind,
        InstrumentKind::Choir,
    ]
    .into_iter()
    .map(|kind| {
        let mut engine = engine_with(kind, Chain::FULL);
        push_all(&mut engine, &phrase(0));
        hash(&mut engine, 24_000)
    })
    .collect()
}

/// An SFZ instrument with a filter and controller modulation at their
/// initial values, a drum kit and its fallback, through the master bus.
fn samplers() -> u64 {
    let mut engine = engine_with(InstrumentKind::Sampler, Chain::FULL);
    let (_, files) = tone_instrument();
    let sfz = "<control> set_cc74=90
        <global> ampeg_release=0.05 cutoff=1200 resonance=6 cutoff_oncc74=2400
        <region> sample=a4.wav pitch_keycenter=69 lokey=0 hikey=74 loop_mode=loop_continuous loop_start=12000 loop_end=17999
        <region> sample=a5.wav pitch_keycenter=81 lokey=75 hikey=127 loop_mode=loop_continuous loop_start=16000 loop_end=23999";
    load_sfz(&mut engine, 0, sfz, &files);
    engine
        .create_part_with(1, InstrumentKind::SamplerKit, Chain::NONE)
        .unwrap();
    let (text, files) = kit_instrument();
    load_sfz(&mut engine, 1, &text, &files);
    push_all(&mut engine, &phrase(0));
    push_all(&mut engine, &phrase(1));
    hash(&mut engine, 30_000)
}

/// The descriptions of the parameters of a part with every stage of 0.2.0,
/// and of the master bus.
fn descriptions() -> u64 {
    let mut engine = engine_with(InstrumentKind::Synth, Chain::from_bits(CHAIN_0_2).unwrap());
    engine.create_part(1, InstrumentKind::Sampler).unwrap();
    let mut hash = Hash::new();
    hash.bytes(engine.params_json(0).unwrap().as_bytes());
    hash.bytes(engine.params_json(1).unwrap().as_bytes());
    hash.bytes(engine.master_params_json().as_bytes());
    hash.0
}

#[test]
#[cfg_attr(
    not(all(target_os = "linux", target_arch = "x86_64")),
    ignore = "the hashes are x86-64 Linux's"
)]
#[cfg_attr(miri, ignore = "too long under Miri")]
fn sessions_from_before_render_the_same_bits() {
    let old = Chain::from_bits(CHAIN_0_2).unwrap();
    let measured = (
        effects(old),
        // Every stage there is now, the ones added since never switched on.
        effects(Chain::ALL),
        instruments(),
        samplers(),
        descriptions(),
    );
    // The first two are the same: a stage that is never switched on changes
    // nothing.
    let expected = (
        0x1b15_44cd_3278_ca6e,
        0x1b15_44cd_3278_ca6e,
        vec![
            0x0ccb_de0e_323a_143a,
            0x5995_ebb5_e201_0369,
            0xb7de_94c4_e8ff_4f57,
            0xe5f1_653a_e710_76ac,
            0xcaf2_167f_af75_f548,
            0xe415_85f5_ee03_4221,
            0x05f8_49f3_0e2e_91cf,
            0xb1b4_4909_3185_71a4,
            0x7e1a_762c_1c9d_753e,
            0x6f93_b226_0c7b_80cf,
            0x91bb_a29d_ce71_baa5,
            0xd942_2ba9_a41a_b806,
            0x908c_8251_0e0c_aa62,
            0x46b0_410d_ee36_2593,
        ],
        0xf9e8_b9f0_d338_19a1,
        0x294a_ce61_9069_9868,
    );
    assert_eq!(measured, expected, "{measured:#018x?}");
}
