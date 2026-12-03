//! The effects of a part's chain that are `manguebyte-dsp`'s processors
//! from end to end: the formant filter, the tape, the ring modulator, the
//! frequency shifter, the transient shaper, the three-band compressor, the
//! stereo widener and the granular delay. Each is an [`Insert`], switched
//! and cross-faded as the others are.
//!
//! The processors glide their own settings and work a frame at a time, so
//! what is here passes parameters on, in their units. The one exception is
//! the three-band compressor's make-up gains, which its compressors apply at
//! once: they glide here.

use manguebyte_core::AudioBuffer;
use manguebyte_dsp::{
    FormantFilter, FrequencyShifter, GranularDelay, MultibandCompressor, ProcessSpec, Processor,
    RingModulator, StereoWidener, TapeSaturation, TransientShaper,
};
use manguebyte_params::{Param, ParamId, ParamSmoother};

use crate::fx::{Clock, Insert};
use crate::params::{self, ChainParams, LEVEL_SMOOTHING};

/// The spec of a part's chain: two channels.
fn stereo(spec: &ProcessSpec) -> ProcessSpec {
    ProcessSpec {
        num_channels: 2,
        ..*spec
    }
}

/// An [`Insert`] that is a processor and nothing else: `$params` names its
/// field of [`ChainParams`], `$set` passes one value on, and `$all` passes
/// all of them.
macro_rules! processor_insert {
    ($(#[$doc:meta])* $name:ident($processor:ty), $make:expr, $set:ident, $all:ident) => {
        $(#[$doc])*
        pub(crate) struct $name {
            processor: $processor,
        }

        impl $name {
            /// Allocates.
            pub(crate) fn new(params: &ChainParams, spec: &ProcessSpec) -> Self {
                let mut processor: $processor = $make;
                processor.prepare(&stereo(spec));
                let mut fx = Self { processor };
                fx.reset(params);
                fx
            }
        }

        impl Insert for $name {
            fn process(&mut self, buffer: &mut AudioBuffer<f32>, _clock: Clock) {
                self.processor.process(buffer);
            }

            fn set_param(&mut self, id: ParamId, value: f64, _idle: bool) {
                // Gliding while silent does not matter: switching on resets.
                $set(&mut self.processor, id, value);
            }

            fn reset(&mut self, params: &ChainParams) {
                $all(&mut self.processor, params);
                // Clears every memory and jumps every glide to where it is
                // heading.
                Processor::<f32>::reset(&mut self.processor);
            }
        }
    };
}

/// Passes each of the parameters named to `set`, with its value.
fn pass<P>(processor: &mut P, set: fn(&mut P, ParamId, f64), values: &[&dyn Param]) {
    for param in values {
        set(processor, param.param_id(), param.plain());
    }
}

fn formant_set(filter: &mut FormantFilter<f32>, id: ParamId, value: f64) {
    match id {
        params::FORMANT_VOWEL => filter.set_vowel(value),
        params::FORMANT_SHIFT => filter.set_shift(value),
        params::FORMANT_GAIN => filter.set_gain_db(value),
        params::FORMANT_MIX => filter.set_mix(value),
        _ => {}
    }
}

fn formant_all(filter: &mut FormantFilter<f32>, params: &ChainParams) {
    let p = &params.formant;
    pass(filter, formant_set, &[&p.vowel, &p.shift, &p.gain, &p.mix]);
}

processor_insert!(
    /// The formant filter: [`FormantFilter`].
    Vowel(FormantFilter<f32>),
    FormantFilter::new(),
    formant_set,
    formant_all
);

fn tape_set(tape: &mut TapeSaturation<f32>, id: ParamId, value: f64) {
    match id {
        params::TAPE_DRIVE => tape.set_drive_db(value),
        params::TAPE_WOW => tape.set_wow_cents(value),
        params::TAPE_FLUTTER => tape.set_flutter_cents(value),
        params::TAPE_MIX => tape.set_mix(value),
        params::TAPE_ASYMMETRY => tape.set_asymmetry(value),
        params::TAPE_DRIFT => tape.set_drift(value),
        params::TAPE_WOW_RATE => tape.set_wow_hz(value),
        params::TAPE_FLUTTER_RATE => tape.set_flutter_hz(value),
        _ => {}
    }
}

fn tape_all(tape: &mut TapeSaturation<f32>, params: &ChainParams) {
    let p = &params.tape;
    pass(
        tape,
        tape_set,
        &[
            &p.drive,
            &p.wow,
            &p.flutter,
            &p.mix,
            &p.asymmetry,
            &p.drift,
            &p.wow_rate,
            &p.flutter_rate,
        ],
    );
}

processor_insert!(
    /// The tape: [`TapeSaturation`], with the drift's path from its default
    /// seed. It delays the part: [`Tape::latency_frames`].
    Tape(TapeSaturation<f32>),
    TapeSaturation::new(),
    tape_set,
    tape_all
);

impl Tape {
    /// How many frames late the tape puts the sound out.
    pub(crate) fn latency_frames(&self) -> usize {
        self.processor.latency_samples()
    }
}

fn ring_set(ring: &mut RingModulator<f32>, id: ParamId, value: f64) {
    match id {
        params::RINGMOD_FREQUENCY => ring.set_frequency_hz(value),
        params::RINGMOD_MIX => ring.set_mix(value),
        params::RINGMOD_SPREAD => ring.set_stereo_phase(value),
        _ => {}
    }
}

fn ring_all(ring: &mut RingModulator<f32>, params: &ChainParams) {
    let p = &params.ringmod;
    pass(ring, ring_set, &[&p.frequency, &p.mix, &p.spread]);
}

processor_insert!(
    /// The ring modulator: [`RingModulator`], with its own oscillator.
    Ring(RingModulator<f32>),
    RingModulator::new(),
    ring_set,
    ring_all
);

fn shift_set(shifter: &mut FrequencyShifter<f32>, id: ParamId, value: f64) {
    match id {
        params::FREQSHIFT_SHIFT => shifter.set_shift_hz(value),
        params::FREQSHIFT_FEEDBACK => shifter.set_feedback(value),
        params::FREQSHIFT_MIX => shifter.set_mix(value),
        _ => {}
    }
}

fn shift_all(shifter: &mut FrequencyShifter<f32>, params: &ChainParams) {
    let p = &params.freqshift;
    pass(shifter, shift_set, &[&p.shift, &p.feedback, &p.mix]);
}

processor_insert!(
    /// The frequency shifter: [`FrequencyShifter`].
    Shifter(FrequencyShifter<f32>),
    FrequencyShifter::new(),
    shift_set,
    shift_all
);

fn transient_set(shaper: &mut TransientShaper<f32>, id: ParamId, value: f64) {
    match id {
        params::TRANSIENT_ATTACK_GAIN => shaper.set_attack_db(value),
        params::TRANSIENT_SUSTAIN_GAIN => shaper.set_sustain_db(value),
        params::TRANSIENT_ATTACK_TIME => shaper.set_attack_ms(value),
        params::TRANSIENT_SUSTAIN_TIME => shaper.set_sustain_ms(value),
        _ => {}
    }
}

fn transient_all(shaper: &mut TransientShaper<f32>, params: &ChainParams) {
    let p = &params.transient;
    pass(
        shaper,
        transient_set,
        &[
            &p.attack_gain,
            &p.sustain_gain,
            &p.attack_time,
            &p.sustain_time,
        ],
    );
}

processor_insert!(
    /// The transient shaper: [`TransientShaper`].
    Transients(TransientShaper<f32>),
    TransientShaper::new(),
    transient_set,
    transient_all
);

fn widen_set(widener: &mut StereoWidener<f32>, id: ParamId, value: f64) {
    match id {
        params::WIDENER_WIDTH => widener.set_width(value),
        params::WIDENER_BASS_MONO => widener.set_bass_mono(value >= 0.5),
        params::WIDENER_BASS_FREQ => widener.set_bass_mono_hz(value),
        _ => {}
    }
}

fn widen_all(widener: &mut StereoWidener<f32>, params: &ChainParams) {
    let p = &params.widener;
    pass(widener, widen_set, &[&p.width, &p.bass_mono, &p.bass_freq]);
}

processor_insert!(
    /// The stereo widener: [`StereoWidener`].
    Widen(StereoWidener<f32>),
    StereoWidener::new(),
    widen_set,
    widen_all
);

fn grains_set(delay: &mut GranularDelay<f32>, id: ParamId, value: f64) {
    match id {
        // The parameters are in seconds, the processor in milliseconds.
        params::GRANULAR_POSITION => delay.set_position_ms(value * 1e3),
        params::GRANULAR_SPRAY => delay.set_spray_ms(value * 1e3),
        params::GRANULAR_SIZE => delay.set_grain_ms(value),
        params::GRANULAR_DENSITY => delay.set_density_hz(value),
        params::GRANULAR_PITCH => delay.set_pitch_semitones(value),
        params::GRANULAR_PITCH_SPRAY => delay.set_pitch_spray(value),
        params::GRANULAR_SPREAD => delay.set_stereo_spread(value),
        params::GRANULAR_FEEDBACK => delay.set_feedback(value),
        params::GRANULAR_MIX => delay.set_mix(value),
        _ => {}
    }
}

fn grains_all(delay: &mut GranularDelay<f32>, params: &ChainParams) {
    let p = &params.granular;
    pass(
        delay,
        grains_set,
        &[
            &p.position,
            &p.spray,
            &p.size,
            &p.density,
            &p.pitch,
            &p.pitch_spray,
            &p.spread,
            &p.feedback,
            &p.mix,
        ],
    );
}

processor_insert!(
    /// The granular delay: [`GranularDelay`], with the random choices of its
    /// default seed, which start again each time it is switched on.
    Grains(GranularDelay<f32>),
    GranularDelay::new(),
    grains_set,
    grains_all
);

/// The three-band compressor: [`MultibandCompressor`].
pub(crate) struct Multiband {
    compressor: MultibandCompressor<f32>,
    /// Each band's make-up gain in decibels, gliding.
    makeup: [ParamSmoother; 3],
}

/// Where the middle and high bands start before the parameters are taken.
const STARTING_CROSSOVERS: (f64, f64) = (200.0, 2_000.0);

impl Multiband {
    /// Allocates.
    pub(crate) fn new(params: &ChainParams, spec: &ProcessSpec) -> Self {
        let (low, high) = STARTING_CROSSOVERS;
        let mut compressor = MultibandCompressor::new(low, high);
        compressor.prepare(&stereo(spec));
        let makeup = [(); 3].map(|()| {
            let mut smoother = ParamSmoother::new(LEVEL_SMOOTHING);
            smoother.prepare(spec.sample_rate, 0.0);
            smoother
        });
        let mut fx = Self { compressor, makeup };
        fx.reset(params);
        fx
    }

    fn moving(&self) -> bool {
        self.makeup.iter().any(ParamSmoother::is_smoothing)
    }

    /// Moves every make-up one frame on and gives it to its compressor.
    fn glide(&mut self) {
        for (band, makeup) in self.makeup.iter_mut().enumerate() {
            let value = makeup.next_value();
            self.compressor
                .band_mut(band)
                .set_makeup_db(f64::from(value));
        }
    }
}

/// The band a per-band parameter belongs to, if `id` is one of `ids`.
fn band_of(id: ParamId, ids: [ParamId; 3]) -> Option<usize> {
    ids.iter().position(|&candidate| candidate == id)
}

impl Insert for Multiband {
    fn process(&mut self, buffer: &mut AudioBuffer<f32>, _clock: Clock) {
        let frames = buffer.num_frames();
        let mut start = 0;
        // A frame at a time while a make-up glides, then the rest at once.
        while start < frames && self.moving() {
            self.glide();
            let compressor = &mut self.compressor;
            buffer.windowed(start..start + 1, |piece| compressor.process(piece));
            start += 1;
        }
        let compressor = &mut self.compressor;
        buffer.windowed(start..frames, |piece| compressor.process(piece));
    }

    fn set_param(&mut self, id: ParamId, value: f64, idle: bool) {
        use params::{
            MULTIBAND_HIGH_ATTACK as HIGH_ATTACK, MULTIBAND_HIGH_MAKEUP as HIGH_MAKEUP,
            MULTIBAND_HIGH_RATIO as HIGH_RATIO, MULTIBAND_HIGH_RELEASE as HIGH_RELEASE,
            MULTIBAND_HIGH_THRESHOLD as HIGH_THRESHOLD, MULTIBAND_LOW_ATTACK as LOW_ATTACK,
            MULTIBAND_LOW_MAKEUP as LOW_MAKEUP, MULTIBAND_LOW_RATIO as LOW_RATIO,
            MULTIBAND_LOW_RELEASE as LOW_RELEASE, MULTIBAND_LOW_THRESHOLD as LOW_THRESHOLD,
            MULTIBAND_MID_ATTACK as MID_ATTACK, MULTIBAND_MID_MAKEUP as MID_MAKEUP,
            MULTIBAND_MID_RATIO as MID_RATIO, MULTIBAND_MID_RELEASE as MID_RELEASE,
            MULTIBAND_MID_THRESHOLD as MID_THRESHOLD,
        };
        let compressor = &mut self.compressor;
        if let Some(band) = band_of(id, [LOW_THRESHOLD, MID_THRESHOLD, HIGH_THRESHOLD]) {
            compressor.band_mut(band).set_threshold_db(value);
        } else if let Some(band) = band_of(id, [LOW_RATIO, MID_RATIO, HIGH_RATIO]) {
            compressor.band_mut(band).set_ratio(value);
        } else if let Some(band) = band_of(id, [LOW_ATTACK, MID_ATTACK, HIGH_ATTACK]) {
            compressor.band_mut(band).set_attack_ms(value);
        } else if let Some(band) = band_of(id, [LOW_RELEASE, MID_RELEASE, HIGH_RELEASE]) {
            compressor.band_mut(band).set_release_ms(value);
        } else if let Some(band) = band_of(id, [LOW_MAKEUP, MID_MAKEUP, HIGH_MAKEUP]) {
            if idle {
                self.makeup[band].reset(value as f32);
                compressor.band_mut(band).set_makeup_db(value);
            } else {
                self.makeup[band].set_target(value as f32);
            }
        } else if id == params::MULTIBAND_KNEE {
            for band in 0..3 {
                compressor.band_mut(band).set_knee_db(value);
            }
        } else if id == params::MULTIBAND_LOW_FREQ {
            compressor.set_crossover_hz(0, value);
        } else if id == params::MULTIBAND_HIGH_FREQ {
            compressor.set_crossover_hz(1, value);
        }
    }

    fn reset(&mut self, params: &ChainParams) {
        let p = &params.multiband;
        let values: [&dyn Param; 18] = [
            &p.low_threshold,
            &p.mid_threshold,
            &p.high_threshold,
            &p.low_ratio,
            &p.mid_ratio,
            &p.high_ratio,
            &p.low_makeup,
            &p.mid_makeup,
            &p.high_makeup,
            &p.low_attack,
            &p.mid_attack,
            &p.high_attack,
            &p.low_release,
            &p.mid_release,
            &p.high_release,
            &p.knee,
            &p.low_freq,
            &p.high_freq,
        ];
        for param in values {
            self.set_param(param.param_id(), param.plain(), true);
        }
        Processor::<f32>::reset(&mut self.compressor);
    }
}
