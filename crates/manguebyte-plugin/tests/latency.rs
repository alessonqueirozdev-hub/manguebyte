//! A convolution whose new engine has another latency changes the plugin's
//! latency after the swap, and the harness reports it as a wrapper would
//! tell a host (TECH_DEBT item 48, ADR 0033).

use std::sync::{Arc, Mutex};

use manguebyte_core::AudioBuffer;
use manguebyte_dsp::{
    Convolution, ConvolutionEngine, ConvolutionLoader, ConvolutionRouting, ConvolutionSettings,
    ProcessContext, ProcessSpec, Processor,
};
use manguebyte_params::param_set;
use manguebyte_plugin::{AudioLayout, Harness, Plugin, PluginInfo, PluginKind, Tail};

struct NoParams {}
param_set!(NoParams {});

/// Where the test finds the loader of the plugin it made.
static LOADER: Mutex<Option<ConvolutionLoader<f32>>> = Mutex::new(None);

/// A reverb that is one convolution, whose latency is the playing
/// engine's.
struct Reverb {
    params: Arc<NoParams>,
    convolution: Convolution<f32>,
}

impl Plugin for Reverb {
    const INFO: PluginInfo = PluginInfo {
        id: "org.manguebyte.test.convolver",
        name: "Convolver",
        vendor: "Manguebyte tests",
        version: "0.1.0",
        description: "A convolution that is swapped while it plays",
        kind: PluginKind::Effect,
    };
    const LAYOUT: AudioLayout = AudioLayout::MONO_EFFECT;
    type Params = NoParams;

    fn new() -> Self {
        let (convolution, loader) = Convolution::<f32>::new();
        *LOADER.lock().unwrap() = Some(loader);
        Self {
            params: Arc::new(NoParams {}),
            convolution,
        }
    }
    fn params(&self) -> Arc<NoParams> {
        Arc::clone(&self.params)
    }
    fn prepare(&mut self, spec: &ProcessSpec) {
        self.convolution.prepare(spec);
    }
    fn process(&mut self, buffer: &mut AudioBuffer<f32>, _: &ProcessContext<'_, f32>) {
        self.convolution.process(buffer);
    }
    fn latency_samples(&self) -> usize {
        self.convolution
            .engine()
            .map_or(0, ConvolutionEngine::latency)
    }
    fn tail_samples(&self) -> Tail {
        Tail::Samples(2_000)
    }
}

fn engine(zero_latency: bool) -> ConvolutionEngine<f32> {
    let mut response = vec![0.0f32; 1001];
    response[0] = 1.0;
    response[1000] = 0.5;
    ConvolutionEngine::new(
        &[response],
        1,
        ConvolutionRouting::Parallel,
        ConvolutionSettings::new()
            .with_partition_size(256)
            .with_zero_latency(zero_latency),
    )
    .unwrap()
}

#[test]
fn a_swap_to_an_engine_with_another_latency_is_reported_after_the_block_that_took_it() {
    let mut harness = Harness::<Reverb>::new(48_000.0, 128);
    let mut loader = LOADER.lock().unwrap().take().unwrap();
    assert_eq!(harness.latency(), 0, "no engine yet");

    // Zero-latency mode: the first engine adds none.
    loader.load(engine(true)).unwrap();
    harness.render(256);
    assert!(harness.take_latency_reports().is_empty(), "0 stays 0");

    // Partition mode: one partition of delay, taken by the next block.
    loader.load(engine(false)).unwrap();
    harness.render(128);
    assert_eq!(harness.take_latency_reports(), [(384, 256)]);
    assert_eq!(harness.latency(), 256);

    // And back.
    loader.load(engine(true)).unwrap();
    harness.render(128);
    assert_eq!(harness.take_latency_reports(), [(512, 0)]);
}
