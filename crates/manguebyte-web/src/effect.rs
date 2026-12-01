//! The effects a part's chain and the master bus can have, by name, code
//! and the picture an editor draws for each.

/// One effect: a stage of a part's chain, or a stage of the master bus.
///
/// The code is what the WebAssembly exports take; for a part's effects,
/// `1 << code` is its bit in [`Chain::bits`](crate::Chain::bits). The
/// low-pass and the reverb keep the bits they always had, 1 and 2.
///
/// A part's effects run in a fixed order, [`Effect::PART_ORDER`]:
///
/// ```text
/// high-pass → low-pass → formant → EQ → drive → tape → bitcrush
///   → ring modulator → frequency shifter → transient shaper → compressor
///   → multiband compressor → chorus → flanger → phaser → tremolo
///   → auto-pan → widener → delay → granular delay → reverb
///   → gain and pan → (send to the master reverb)
/// ```
///
/// Tone shaping first, so that what is distorted and compressed is the
/// sound as it was meant to be heard; dynamics before modulation, so that
/// the compressor does not pump with the sweep; the stereo image after the
/// stages that move it; time effects last, so that every echo and every
/// reflection carries the colour of the stages before it, as an echo of a
/// guitar through its pedals does. A part without the stages added after
/// 0.2.0 runs the others in the order they always had.
///
/// There is no vocoder: `manguebyte-dsp`'s [`Vocoder`](manguebyte_dsp::Vocoder)
/// imposes the spectrum of one signal on another, and a part's chain has one
/// signal. Without a second one it is a filter bank shaping the part by
/// itself, not a vocoder.
///
/// The master bus ([`Effect::MASTER_ORDER`]) adds the parts and the return
/// of its shared reverb, then runs the glue compressor, the master gain and
/// the limiter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Effect {
    /// Code 0: the resonant low-pass filter, `lowpass.*`.
    Lowpass,
    /// Code 1: the reverb, `reverb.*` on a part and `master.reverb.*` on
    /// the master bus.
    Reverb,
    /// Code 2: the resonant high-pass filter, `highpass.*`.
    Highpass,
    /// Code 3: the three-band equaliser, `eq.*`.
    Eq,
    /// Code 4: drive into a waveshaper, `drive.*`.
    Drive,
    /// Code 5: the bitcrusher, `bitcrush.*`.
    Bitcrush,
    /// Code 6: the compressor, `compressor.*`.
    Compressor,
    /// Code 7: the chorus, `chorus.*`.
    Chorus,
    /// Code 8: the flanger, `flanger.*`.
    Flanger,
    /// Code 9: the phaser, `phaser.*`.
    Phaser,
    /// Code 10: the tremolo, `tremolo.*`.
    Tremolo,
    /// Code 11: the auto-pan, `autopan.*`.
    Autopan,
    /// Code 12: the delay, `delay.*`.
    Delay,
    /// Code 13: the master bus's glue compressor, `master.glue.*`.
    Glue,
    /// Code 14: the master bus's true-peak limiter, `master.limiter.*`.
    Limiter,
    /// Code 15: the formant (vowel) filter, `formant.*`.
    Formant,
    /// Code 16: tape saturation with wow and flutter, `tape.*`. It delays
    /// its part: see [`Engine::part_latency_frames`](crate::Engine::part_latency_frames).
    Tape,
    /// Code 17: the ring modulator, `ringmod.*`.
    Ringmod,
    /// Code 18: the frequency shifter, `freqshift.*`.
    Freqshift,
    /// Code 19: the transient shaper, `transient.*`.
    Transient,
    /// Code 20: the three-band compressor, `multiband.*`.
    Multiband,
    /// Code 21: the stereo widener, `widener.*`.
    Widener,
    /// Code 22: the granular delay, `granular.*`.
    Granular,
}

/// What an editor draws for an effect, as the `visual` field of the
/// parameter JSON names it. [`Engine::effect_curve`](crate::Engine::effect_curve)
/// gives the points; the axes depend on the kind:
///
/// | Kind | `x` | `y` |
/// |------|-----|-----|
/// | `filter_curve`, `eq_curve` | frequency, Hz, spaced evenly in octaves | gain, dB (for the multiband compressor, of a steady full-scale sine) |
/// | `transfer_curve` | input level, dBFS (compressor, glue, limiter); input sample, -1 to 1 (drive, tape) | output level, dBFS; output sample |
/// | `lfo_shape` | position in one cycle, 0 to 1 | what the cycle moves: delay in ms (chorus, flanger), frequency in Hz (phaser), gain 0 to 1 (tremolo), position -1 to 1 (auto-pan), gain -1 to 1 (ring modulator) |
/// | `delay_taps` | time after the sound, s | gain of the echo heard then |
/// | `reverb_decay` | time after the sound, s | level of the tail, dB |
/// | `bitcrush_steps` | input sample, -1 to 1 | output sample |
/// | `frequency_map` | frequency in, Hz, spaced evenly in octaves | frequency out, Hz (frequency shifter) |
/// | `gain_envelope` | time after a hit, s | gain the transient shaper applies, dB |
/// | `width_curve` | frequency, Hz, spaced evenly in octaves | gain of the side signal, 0 to 2 (widener) |
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Visual {
    /// The frequency response of a filter.
    FilterCurve,
    /// The frequency response of the equaliser.
    EqCurve,
    /// Output level against input level.
    TransferCurve,
    /// One cycle of a modulation.
    LfoShape,
    /// The echoes of one sound.
    DelayTaps,
    /// The decay of a reverb's tail.
    ReverbDecay,
    /// The staircase of a quantiser.
    BitcrushSteps,
    /// Where each frequency is moved to.
    FrequencyMap,
    /// A gain against the time since a hit.
    GainEnvelope,
    /// The stereo width against frequency.
    WidthCurve,
}

impl Visual {
    /// The kind's name in the JSON: `"filter_curve"` and so on.
    pub const fn name(self) -> &'static str {
        match self {
            Self::FilterCurve => "filter_curve",
            Self::EqCurve => "eq_curve",
            Self::TransferCurve => "transfer_curve",
            Self::LfoShape => "lfo_shape",
            Self::DelayTaps => "delay_taps",
            Self::ReverbDecay => "reverb_decay",
            Self::BitcrushSteps => "bitcrush_steps",
            Self::FrequencyMap => "frequency_map",
            Self::GainEnvelope => "gain_envelope",
            Self::WidthCurve => "width_curve",
        }
    }
}

impl Effect {
    /// Every effect, in the order of its code.
    pub const ALL: [Self; 23] = [
        Self::Lowpass,
        Self::Reverb,
        Self::Highpass,
        Self::Eq,
        Self::Drive,
        Self::Bitcrush,
        Self::Compressor,
        Self::Chorus,
        Self::Flanger,
        Self::Phaser,
        Self::Tremolo,
        Self::Autopan,
        Self::Delay,
        Self::Glue,
        Self::Limiter,
        Self::Formant,
        Self::Tape,
        Self::Ringmod,
        Self::Freqshift,
        Self::Transient,
        Self::Multiband,
        Self::Widener,
        Self::Granular,
    ];

    /// The effects of a part, in the order the chain runs them.
    pub const PART_ORDER: [Self; 21] = [
        Self::Highpass,
        Self::Lowpass,
        Self::Formant,
        Self::Eq,
        Self::Drive,
        Self::Tape,
        Self::Bitcrush,
        Self::Ringmod,
        Self::Freqshift,
        Self::Transient,
        Self::Compressor,
        Self::Multiband,
        Self::Chorus,
        Self::Flanger,
        Self::Phaser,
        Self::Tremolo,
        Self::Autopan,
        Self::Widener,
        Self::Delay,
        Self::Granular,
        Self::Reverb,
    ];

    /// The effects of the master bus, in the order it runs them: the
    /// shared reverb's return joins the parts first.
    pub const MASTER_ORDER: [Self; 3] = [Self::Reverb, Self::Glue, Self::Limiter];

    /// The code the WebAssembly exports use.
    pub const fn code(self) -> u32 {
        match self {
            Self::Lowpass => 0,
            Self::Reverb => 1,
            Self::Highpass => 2,
            Self::Eq => 3,
            Self::Drive => 4,
            Self::Bitcrush => 5,
            Self::Compressor => 6,
            Self::Chorus => 7,
            Self::Flanger => 8,
            Self::Phaser => 9,
            Self::Tremolo => 10,
            Self::Autopan => 11,
            Self::Delay => 12,
            Self::Glue => 13,
            Self::Limiter => 14,
            Self::Formant => 15,
            Self::Tape => 16,
            Self::Ringmod => 17,
            Self::Freqshift => 18,
            Self::Transient => 19,
            Self::Multiband => 20,
            Self::Widener => 21,
            Self::Granular => 22,
        }
    }

    /// The effect with this code, if there is one.
    pub const fn from_code(code: u32) -> Option<Self> {
        if (code as usize) < Self::ALL.len() {
            Some(Self::ALL[code as usize])
        } else {
            None
        }
    }

    /// The effect's name, the prefix of its parameters' identifiers:
    /// `"lowpass"`, `"delay"`, `"glue"` and so on.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Lowpass => "lowpass",
            Self::Reverb => "reverb",
            Self::Highpass => "highpass",
            Self::Eq => "eq",
            Self::Drive => "drive",
            Self::Bitcrush => "bitcrush",
            Self::Compressor => "compressor",
            Self::Chorus => "chorus",
            Self::Flanger => "flanger",
            Self::Phaser => "phaser",
            Self::Tremolo => "tremolo",
            Self::Autopan => "autopan",
            Self::Delay => "delay",
            Self::Glue => "glue",
            Self::Limiter => "limiter",
            Self::Formant => "formant",
            Self::Tape => "tape",
            Self::Ringmod => "ringmod",
            Self::Freqshift => "freqshift",
            Self::Transient => "transient",
            Self::Multiband => "multiband",
            Self::Widener => "widener",
            Self::Granular => "granular",
        }
    }

    /// The effect with this name.
    ///
    /// ```
    /// use manguebyte_web::Effect;
    ///
    /// assert_eq!(Effect::from_name("delay"), Some(Effect::Delay));
    /// assert_eq!(Effect::from_name("echo"), None);
    /// ```
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|effect| effect.name() == name)
    }

    /// What an editor draws for the effect.
    pub const fn visual(self) -> Visual {
        match self {
            Self::Lowpass | Self::Highpass | Self::Formant => Visual::FilterCurve,
            Self::Eq | Self::Multiband => Visual::EqCurve,
            Self::Drive | Self::Tape | Self::Compressor | Self::Glue | Self::Limiter => {
                Visual::TransferCurve
            }
            Self::Bitcrush => Visual::BitcrushSteps,
            Self::Chorus
            | Self::Flanger
            | Self::Phaser
            | Self::Tremolo
            | Self::Autopan
            | Self::Ringmod => Visual::LfoShape,
            Self::Delay | Self::Granular => Visual::DelayTaps,
            Self::Reverb => Visual::ReverbDecay,
            Self::Freqshift => Visual::FrequencyMap,
            Self::Transient => Visual::GainEnvelope,
            Self::Widener => Visual::WidthCurve,
        }
    }

    /// Whether a part's chain can have the effect. The glue compressor and
    /// the limiter belong to the master bus only.
    pub const fn is_part_effect(self) -> bool {
        !matches!(self, Self::Glue | Self::Limiter)
    }

    /// Whether the master bus has the effect: the glue compressor, the
    /// limiter, and the shared reverb.
    pub const fn is_master_effect(self) -> bool {
        matches!(self, Self::Glue | Self::Limiter | Self::Reverb)
    }

    /// The effect's bit in [`Chain::bits`](crate::Chain::bits), or 0 for an
    /// effect of the master bus only.
    pub const fn bit(self) -> u32 {
        if self.is_part_effect() {
            1 << self.code()
        } else {
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_names_and_bits_round_trip() {
        for (code, effect) in Effect::ALL.into_iter().enumerate() {
            assert_eq!(effect.code(), code as u32);
            assert_eq!(Effect::from_code(code as u32), Some(effect));
            assert_eq!(Effect::from_name(effect.name()), Some(effect));
        }
        assert_eq!(Effect::from_code(Effect::ALL.len() as u32), None);
        assert_eq!(Effect::Lowpass.bit(), 1);
        assert_eq!(Effect::Reverb.bit(), 2);
        assert_eq!(Effect::Glue.bit(), 0);
        let mut order: Vec<Effect> = Effect::PART_ORDER.to_vec();
        order.sort_by_key(|effect| effect.code());
        let parts: Vec<Effect> = Effect::ALL
            .into_iter()
            .filter(|effect| effect.is_part_effect())
            .collect();
        assert_eq!(order, parts, "the order has every part effect once");
    }
}
