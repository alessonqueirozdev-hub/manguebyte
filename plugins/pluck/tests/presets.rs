//! Mangue Pluck's factory presets: each loads, plays, and stays under the
//! output ceiling; loading one is recognised again, and saved with the
//! state.

use mangue_pluck::{OUTPUT_CEILING_DB, Pluck};
use manguebyte::prelude::*;

const RATE: f64 = 48_000.0;

#[test]
fn every_preset_loads_plays_and_stays_under_the_ceiling() {
    let ceiling = decibels::db_to_gain(OUTPUT_CEILING_DB) as f32;
    let mut harness = Harness::<Pluck>::new(RATE, 128);
    let count = harness.presets().len();
    assert!(count >= 4, "Pluck ships presets");
    for index in 0..count {
        harness.load_preset(index).unwrap();
        assert_eq!(harness.current_preset(), Some(index));
        // Events are on the timeline, which each render moves along.
        let start = harness.position();
        for key in [60, 64, 67] {
            harness.note(start, 24_000, key, 0.9);
        }
        let out = harness.render(48_000);
        let peak = out.peak();
        assert!(peak.is_finite() && peak > 0.001, "preset {index} is silent");
        assert!(peak <= ceiling, "preset {index} peaks at {peak}");
        harness.reset();
    }
}

#[test]
fn a_preset_travels_in_the_state() {
    let harness = Harness::<Pluck>::new(RATE, 128);
    harness.load_preset(3).unwrap();
    let saved = harness.save_state();
    let other = Harness::<Pluck>::new(RATE, 128);
    assert_eq!(other.current_preset(), Some(0));
    other.load_state(&saved).unwrap();
    assert_eq!(other.current_preset(), Some(3));
}
