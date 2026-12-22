//! Auxiliary input buses through the harness: audio routed to a bus reaches
//! the plugin lined up with the main input whatever the blocks, a bus the
//! host switched off is not given, and one switched on with nothing routed
//! is silent.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use manguebyte_core::AudioBuffer;
use manguebyte_dsp::{ProcessContext, ProcessSpec};
use manguebyte_params::param_set;
use manguebyte_plugin::output::OutputBuffer;
use manguebyte_plugin::{
    AudioLayout, AuxInput, AuxInputs, AuxOutputs, Harness, Plugin, PluginInfo, PluginKind,
};

struct NoParams {}
param_set!(NoParams {});

/// How many times each bus was given to the plugin, and how many of those
/// held only silence.
static GIVEN: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];
static SILENT: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];

/// Adds to the main input `(bus + 1)` times each auxiliary input's first
/// channel, so that a sum says which buses were given and where.
struct Adder {
    params: Arc<NoParams>,
}

impl Plugin for Adder {
    const INFO: PluginInfo = PluginInfo {
        id: "org.manguebyte.test.adder",
        name: "Adder",
        vendor: "Manguebyte",
        version: "1.0.0",
        description: "Adds its auxiliary inputs",
        kind: PluginKind::Effect,
    };
    const LAYOUT: AudioLayout = AudioLayout::MONO_EFFECT;
    const AUX_INPUTS: &'static [AuxInput] = &[
        AuxInput::new("One", 1),
        AuxInput::stereo("Two"),
        AuxInput::new("Three", 1).inactive(),
    ];
    type Params = NoParams;

    fn new() -> Self {
        Self {
            params: Arc::new(NoParams {}),
        }
    }
    fn params(&self) -> Arc<NoParams> {
        Arc::clone(&self.params)
    }
    fn prepare(&mut self, _: &ProcessSpec) {}
    fn process(&mut self, _: &mut AudioBuffer<f32>, _: &ProcessContext<'_, f32>) {
        unreachable!("the harness calls process_with_inputs");
    }
    fn process_with_inputs(
        &mut self,
        buffer: &mut AudioBuffer<f32>,
        _: &ProcessContext<'_, f32>,
        _: &mut OutputBuffer,
        _: &mut AuxOutputs,
        inputs: &AuxInputs,
    ) {
        assert_eq!(inputs.len(), 3);
        for index in 0..inputs.len() {
            let Some(bus) = inputs.bus(index) else {
                continue;
            };
            assert_eq!(
                bus.num_frames(),
                buffer.num_frames(),
                "as long as the block"
            );
            assert_eq!(bus.num_channels(), Adder::AUX_INPUTS[index].channels);
            GIVEN[index].fetch_add(1, Ordering::Relaxed);
            if bus.channel(0).iter().all(|&s| s == 0.0) {
                SILENT[index].fetch_add(1, Ordering::Relaxed);
            }
            let weight = (index + 1) as f32;
            for (out, &sample) in buffer.channel_mut(0).iter_mut().zip(bus.channel(0)) {
                *out += weight * sample;
            }
        }
    }
}

fn reset_counts() {
    for count in GIVEN.iter().chain(&SILENT) {
        count.store(0, Ordering::Relaxed);
    }
}

fn ramp(frames: usize, step: f32) -> AudioBuffer<f32> {
    let mut buffer = AudioBuffer::new(1, frames);
    for (frame, sample) in buffer.channel_mut(0).iter_mut().enumerate() {
        *sample = frame as f32 * step;
    }
    buffer
}

/// These tests share the counters.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn routed_audio_lines_up_with_the_input_whatever_the_blocks() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    reset_counts();
    let mut harness = Harness::<Adder>::new(48_000.0, 64).with_block_pattern(&[64, 7, 33]);
    let main = ramp(500, 1.0);
    let one = ramp(500, 0.5);
    let mut two = AudioBuffer::new(2, 500);
    two.channel_mut(0)
        .copy_from_slice(ramp(500, 0.25).channel(0));
    two.channel_mut(1).fill(9.0);
    let out = harness.process_with_aux_inputs(&main, &[Some(&one), Some(&two)]);
    for frame in 0..500 {
        let f = frame as f32;
        // One is `0.5 f` once, Two is `0.25 f` twice over.
        assert_eq!(
            out.channel(0)[frame],
            f + 0.5 * f + 2.0 * 0.25 * f,
            "frame {frame}"
        );
    }
    assert_eq!(
        GIVEN[2].load(Ordering::Relaxed),
        0,
        "the third was not routed"
    );
    assert!(GIVEN[0].load(Ordering::Relaxed) > 1, "in several blocks");
}

#[test]
fn a_bus_without_audio_is_switched_off_and_not_given() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    reset_counts();
    let mut harness = Harness::<Adder>::new(48_000.0, 64);
    let main = ramp(100, 1.0);
    let one = ramp(100, 1.0);
    let out = harness.process_with_aux_inputs(&main, &[None, Some(&one)]);
    assert_eq!(GIVEN[0].load(Ordering::Relaxed), 0);
    assert_eq!(
        GIVEN[2].load(Ordering::Relaxed),
        0,
        "past the end is off too"
    );
    assert_eq!(out.channel(0)[10], 10.0 + 2.0 * 10.0);

    // With none routed, every bus is off.
    reset_counts();
    let out = harness.process_with_aux_inputs(&main, &[]);
    assert!(GIVEN.iter().all(|given| given.load(Ordering::Relaxed) == 0));
    assert_eq!(out.channel(0), main.channel(0));
}

#[test]
fn a_bus_that_is_on_with_nothing_routed_is_silent() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    reset_counts();
    let mut harness = Harness::<Adder>::new(48_000.0, 64);
    let main = ramp(80, 1.0);
    // `process` routes nothing: the two buses that are on by default are
    // given, silent; the one declared inactive is not.
    let out = harness.process(&main);
    assert_eq!(out.channel(0), main.channel(0));
    assert_eq!(
        GIVEN[0].load(Ordering::Relaxed),
        2,
        "two blocks of 64 and 16"
    );
    assert_eq!(SILENT[0].load(Ordering::Relaxed), 2);
    assert_eq!(GIVEN[1].load(Ordering::Relaxed), 2);
    assert_eq!(GIVEN[2].load(Ordering::Relaxed), 0, "off by default");

    reset_counts();
    harness.set_aux_input_active(0, false);
    harness.set_aux_input_active(2, true);
    harness.process(&main);
    assert_eq!(GIVEN[0].load(Ordering::Relaxed), 0);
    assert_eq!(GIVEN[2].load(Ordering::Relaxed), 2);
}

#[test]
#[should_panic(expected = "has 3 auxiliary inputs, not 4")]
fn more_buses_than_the_plugin_declares_is_a_mistake() {
    let mut harness = Harness::<Adder>::new(48_000.0, 64);
    let main = ramp(8, 1.0);
    let bus = ramp(8, 1.0);
    harness.process_with_aux_inputs(&main, &[Some(&bus), Some(&bus), Some(&bus), Some(&bus)]);
}
