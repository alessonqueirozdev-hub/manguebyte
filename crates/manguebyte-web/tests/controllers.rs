//! Controllers reach a sampler part from a record: the values
//! `<opcode>_onccN` modulations read, at full precision, on the frame the
//! record names, and the pedal and the channel mode messages of MIDI.

mod common;

use common::*;
use manguebyte_web::{Chain, Engine, EventRecord, InstrumentKind};

/// A sampler part, 0, with an instrument made of `sfz` alone: its regions
/// play generated sines.
fn rig(sfz: &str) -> Engine {
    let mut engine = engine_with(InstrumentKind::Sampler, Chain::NONE);
    load_sfz_unmeasured(&mut engine, 0, sfz, &[]);
    engine
}

/// A sine whose volume is controller 300, 0 to 100 percent.
const VOLUME_ON_300: &str = "<control> set_hdcc300=1 <region> sample=*sine amplitude=0 amplitude_oncc300=100 ampeg_release=0.05";

fn ratio(loud: &[f32], quiet: &[f32]) -> f64 {
    f64::from(peak(quiet)) / f64::from(peak(loud))
}

#[test]
fn a_controller_set_by_a_record_moves_the_volume_it_is_bound_to() {
    let mut engine = rig(VOLUME_ON_300);
    push_all(
        &mut engine,
        &[
            EventRecord::note_on(0, 0, 69, 1.0),
            EventRecord::controller(20_000, 0, 300, 0.25),
            EventRecord::controller(30_000, 0, 300, 1.0),
        ],
    );
    let (left, _) = render(&mut engine, 40_000, 128);
    let full = &left[10_000..19_000];
    // Ten milliseconds, 480 frames, to get there.
    let quarter = &left[21_000..29_000];
    let again = &left[31_000..39_000];
    assert!(
        (ratio(full, quarter) - 0.25).abs() < 0.01,
        "{}",
        ratio(full, quarter)
    );
    assert!(
        (ratio(full, again) - 1.0).abs() < 0.01,
        "{}",
        ratio(full, again)
    );
    // On its frame: nothing moves before it, and the line between is a
    // straight one, which a step would not be.
    assert!(ratio(full, &left[19_000..19_900]) > 0.99);
    let middle = f64::from(peak(&left[20_230..20_250])) / f64::from(peak(full));
    assert!(middle > 0.4 && middle < 0.9, "{middle}");
}

#[test]
fn a_controller_below_120_has_the_precision_of_the_record_not_of_a_midi_byte() {
    let sfz = "<region> sample=*sine amplitude=0 amplitude_oncc1=100";
    let at = |value: f64| {
        let mut engine = rig(sfz);
        push_all(
            &mut engine,
            &[
                EventRecord::controller(0, 0, 1, value),
                EventRecord::note_on(4_000, 0, 69, 1.0),
            ],
        );
        let (left, _) = render(&mut engine, 12_000, 128);
        peak(&left[6_000..])
    };
    let whole = f64::from(at(1.0));
    assert!(
        (f64::from(at(0.5)) / whole - 0.5).abs() < 0.002,
        "{}",
        f64::from(at(0.5)) / whole
    );
    // A value that is not a multiple of 1/127.
    assert!((f64::from(at(0.3)) / whole - 0.3).abs() < 0.002);
    assert_eq!(at(0.0), 0.0);
}

#[test]
fn a_value_out_of_range_is_held_to_it_and_a_controller_out_of_range_is_ignored() {
    let sfz = "<region> sample=*sine amplitude=0 amplitude_oncc300=100";
    let at = |value: f64| {
        let mut engine = rig(sfz);
        push_all(
            &mut engine,
            &[
                EventRecord::controller(0, 0, 300, value),
                EventRecord::note_on(4_000, 0, 69, 1.0),
            ],
        );
        let (left, _) = render(&mut engine, 12_000, 128);
        peak(&left[6_000..])
    };
    assert_eq!(at(7.0), at(1.0));
    assert_eq!(at(-3.0), 0.0);
    let mut engine = rig(sfz);
    for controller in [512u32, 70_000, u32::MAX] {
        let record = EventRecord {
            param: controller,
            ..EventRecord::controller(0, 0, 0, 0.5)
        };
        assert_eq!(engine.push(record), manguebyte_web::Pushed::Ignored);
    }
    assert_eq!(engine.stats().ignored, 3);
    let top = EventRecord::controller(0, 0, 511, 0.5);
    assert_eq!(engine.push(top), manguebyte_web::Pushed::Queued);
}

#[test]
fn a_controller_set_before_the_instrument_loads_stays_set() {
    let mut engine = engine_with(InstrumentKind::Sampler, Chain::NONE);
    push_all(&mut engine, &[EventRecord::controller(0, 0, 300, 0.25)]);
    render(&mut engine, 2_000, 128);
    load_sfz_unmeasured(&mut engine, 0, VOLUME_ON_300, &[]);
    let now = engine.frame();
    push_all(&mut engine, &[EventRecord::note_on(now, 0, 69, 1.0)]);
    let (left, _) = render(&mut engine, 8_000, 128);
    // The instrument starts it at 1: the part has been told 0.25.
    let mut plain = rig(VOLUME_ON_300);
    push_all(&mut plain, &[EventRecord::note_on(0, 0, 69, 1.0)]);
    let (reference, _) = render(&mut plain, 8_000, 128);
    assert!((ratio(&reference[4_000..], &left[4_000..]) - 0.25).abs() < 0.01);
}

#[test]
fn the_region_filter_opens_and_closes_with_its_controller() {
    // A sine at about 4 kHz through a low-pass at 500 Hz, which controller
    // 74 raises by four octaves.
    let sfz = "<control> set_hdcc74=0
        <region> sample=*sine cutoff=500 fil_type=lpf_2p cutoff_oncc74=4800 ampeg_release=0.05";
    let mut engine = rig(sfz);
    push_all(
        &mut engine,
        &[
            EventRecord::note_on(0, 0, 108, 1.0),
            EventRecord::controller(20_000, 0, 74, 1.0),
            EventRecord::controller(40_000, 0, 74, 0.0),
        ],
    );
    let (left, _) = render(&mut engine, 60_000, 128);
    let closed = peak(&left[10_000..19_000]);
    let open = peak(&left[30_000..39_000]);
    let closed_again = peak(&left[52_000..59_000]);
    assert!(open > 0.3, "{open}");
    assert!(closed < 0.2 * open, "closed {closed}, open {open}");
    assert!(closed_again < 0.2 * open, "{closed_again}");
}

#[test]
fn the_pedal_holds_a_note_on_its_channel_and_lets_it_go() {
    let sfz = "<region> sample=*sine ampeg_release=0.05";
    let run = |pedal_channel: u8| {
        let mut engine = rig(sfz);
        push_all(
            &mut engine,
            &[
                EventRecord::controller(100, 0, 64, 1.0).with_channel(pedal_channel),
                EventRecord::note_on(200, 0, 69, 1.0),
                EventRecord::note_off(4_000, 0, 69),
                EventRecord::controller(30_000, 0, 64, 0.0).with_channel(pedal_channel),
            ],
        );
        render(&mut engine, 20_000, 128);
        let held = engine.active_voices(0).unwrap();
        render(&mut engine, 20_000, 128);
        (held, engine.active_voices(0).unwrap())
    };
    // On the note's channel: held while the pedal is down, gone after.
    assert_eq!(run(0), (1, 0));
    // On another: nothing holds it.
    assert_eq!(run(1), (0, 0));
}

#[test]
fn all_notes_off_and_all_sound_off_are_the_channels() {
    let sfz = "<region> sample=*sine ampeg_release=0.2";
    for controller in [123u16, 120] {
        let mut engine = rig(sfz);
        push_all(
            &mut engine,
            &[
                EventRecord::note_on(0, 0, 60, 1.0),
                EventRecord::note_on(0, 0, 64, 1.0).with_channel(3),
                EventRecord::controller(2_000, 0, controller, 1.0),
            ],
        );
        render(&mut engine, 60_000, 128);
        // The note on channel 3 plays on.
        assert_eq!(engine.active_voices(0), Some(1), "{controller}");
    }
    // Reset all controllers puts the instrument's values back.
    let mut engine = rig(VOLUME_ON_300);
    push_all(
        &mut engine,
        &[
            EventRecord::note_on(0, 0, 69, 1.0),
            EventRecord::controller(2_000, 0, 300, 0.1),
            EventRecord::controller(20_000, 0, 121, 0.0),
        ],
    );
    let (left, _) = render(&mut engine, 40_000, 128);
    // 300 is not one of the controllers 121 puts back: it stays.
    assert!(peak(&left[30_000..39_000]) < 0.2 * peak(&left[1_000..1_900]));
}

#[test]
fn a_part_that_plays_no_sfz_instrument_leaves_the_record_unrouted() {
    let mut engine = engine_with(InstrumentKind::Synth, Chain::NONE);
    push_all(
        &mut engine,
        &[
            EventRecord::controller(10, 0, 74, 0.5),
            EventRecord::controller(10, 9, 74, 0.5),
        ],
    );
    render(&mut engine, 256, 128);
    assert_eq!(engine.stats().unrouted, 2);
    assert_eq!(engine.stats().applied, 2);
}

#[test]
fn a_cancel_drops_a_controller_that_is_waiting() {
    let mut engine = rig(VOLUME_ON_300);
    push_all(
        &mut engine,
        &[
            EventRecord::note_on(0, 0, 69, 1.0),
            EventRecord::controller(30_000, 0, 300, 0.0),
            EventRecord::cancel(10_000, 0),
            EventRecord::note_on(10_000, 0, 69, 1.0),
        ],
    );
    let (left, _) = render(&mut engine, 40_000, 128);
    assert_eq!(engine.stats().cancelled, 1);
    assert!(
        peak(&left[32_000..39_000]) > 0.1,
        "the controller still came"
    );
}

#[test]
fn controllers_are_the_same_in_every_quantum() {
    let sfz = "<control> set_hdcc300=1 set_hdcc74=0.3
        <global> ampeg_release=0.05
        <region> sample=*sine lokey=0 hikey=70 cutoff=800 cutoff_oncc74=4800 amplitude=0 amplitude_oncc300=100 pan_oncc1=100
        <region> sample=*sine lokey=71 hikey=127 amplitude=0 amplitude_oncc300=100 tune_oncc2=1200";
    let render_in = |quantum: usize| {
        let mut engine = rig(sfz);
        let mut records = vec![
            EventRecord::controller(0, 0, 64, 1.0),
            EventRecord::note_on(100, 0, 60, 1.0),
            EventRecord::note_on(100, 0, 80, 0.7).with_accent(true),
            EventRecord::note_off(2_000, 0, 60),
        ];
        for (index, controller) in [300u16, 74, 1, 2, 300, 74, 130].into_iter().enumerate() {
            let frame = 1_003 + index as u64 * 1_777;
            records.push(EventRecord::controller(
                frame,
                0,
                controller,
                (index as f64 * 0.17) % 1.0,
            ));
            // A note on the very frame of a change.
            records.push(EventRecord::note_on(frame, 0, 55 + index as u8 * 5, 0.8));
        }
        records.push(EventRecord::controller(14_000, 0, 64, 0.0));
        records.push(EventRecord::controller(16_000, 0, 123, 1.0));
        push_all(&mut engine, &records);
        let (left, right) = render(&mut engine, 24_000, quantum);
        (bits(&left), bits(&right))
    };
    let reference = render_in(1);
    assert!(
        reference
            .0
            .iter()
            .any(|&sample| f32::from_bits(sample) != 0.0)
    );
    for quantum in [7, 128, 512] {
        assert_eq!(render_in(quantum), reference, "quanta of {quantum}");
    }
}
