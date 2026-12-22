//! Factory presets: named sets of parameter values a plugin declares.

use std::fmt;

use manguebyte_params::ParamSet;

use crate::Plugin;

/// A preset a plugin ships, such as "Dark pad": a name and the values of
/// some of its parameters.
///
/// A plugin lists them in [`Plugin::PRESETS`]. A preset names parameters by
/// their string identifier and gives each a value in the parameter's own
/// unit (what `Param::plain` reads). A parameter a preset does not name goes
/// to its default when the preset is loaded, so loading a preset gives the
/// same sound whatever was set before it.
///
/// A preset is nothing but those values. Loading one writes the parameters,
/// as an editor or a restored state would, from any thread, and the plugin
/// sees the changes as events like any others. What a host saves afterwards
/// is the plugin's ordinary state ([`save_state`](crate::save_state)), and a
/// preset is recognised again from the values ([`current_preset`]), so
/// nothing extra is stored (ADR 0034).
///
/// ```
/// use manguebyte_plugin::Preset;
///
/// const PRESETS: &[Preset] = &[
///     Preset::new("Init", &[]),
///     Preset::new("Dark pad", &[("cutoff", 800.0), ("resonance", 0.3)]),
/// ];
/// assert_eq!(PRESETS[1].values.len(), 2);
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Preset {
    /// The name hosts list it by. Not empty.
    pub name: &'static str,
    /// The parameters it sets, by string identifier, with their values in
    /// the parameters' own units.
    pub values: &'static [(&'static str, f64)],
}

impl Preset {
    /// A preset of `name` that sets `values`.
    pub const fn new(name: &'static str, values: &'static [(&'static str, f64)]) -> Self {
        Self { name, values }
    }
}

/// Why a preset is not well formed, or could not be loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresetError {
    /// The plugin has no preset with this index.
    NoSuchPreset(usize),
    /// A preset has an empty name; holds its index.
    EmptyName(usize),
    /// A preset sets a parameter the plugin does not have.
    NoSuchParam {
        /// The preset's name.
        preset: &'static str,
        /// The identifier it names.
        param: &'static str,
    },
}

impl fmt::Display for PresetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSuchPreset(index) => write!(f, "the plugin has no preset {index}"),
            Self::EmptyName(index) => write!(f, "preset {index} has no name"),
            Self::NoSuchParam { preset, param } => write!(
                f,
                "preset \"{preset}\" sets \"{param}\", which is not a parameter"
            ),
        }
    }
}

impl std::error::Error for PresetError {}

/// Checks the presets of `P`: each has a name and sets only parameters that
/// exist in `params`. Allocates nothing, but walks the parameters; call it
/// while audio is stopped (the [`Harness`](crate::Harness) and every wrapper
/// do, when they create the plugin).
pub fn validate_presets<P: Plugin>(params: &P::Params) -> Result<(), PresetError> {
    for (index, preset) in P::PRESETS.iter().enumerate() {
        if preset.name.is_empty() {
            return Err(PresetError::EmptyName(index));
        }
        check_params(preset, params)?;
    }
    Ok(())
}

fn check_params(preset: &Preset, params: &dyn ParamSet) -> Result<(), PresetError> {
    for &(id, _) in preset.values {
        if params.find(id).is_none() {
            return Err(PresetError::NoSuchParam {
                preset: preset.name,
                param: id,
            });
        }
    }
    Ok(())
}

/// Loads preset `index` of `P` into `params`: every parameter goes to its
/// default, then the preset's values are set. Nothing changes if the preset
/// does not exist or names a parameter that does not. Safe from any thread,
/// and real-time safe: it only writes parameters, which are atomics.
pub fn apply_preset<P: Plugin>(params: &P::Params, index: usize) -> Result<(), PresetError> {
    let preset = P::PRESETS
        .get(index)
        .ok_or(PresetError::NoSuchPreset(index))?;
    check_params(preset, params)?;
    params.visit(&mut |param| param.set_plain(param.default_plain()));
    for &(id, value) in preset.values {
        if let Some(param) = params.find(id) {
            param.set_plain(value);
        }
    }
    Ok(())
}

/// The first preset of `P` whose values `params` hold now, or `None` if
/// they match none: the plugin was changed after a preset was loaded, or
/// none was. A parameter a preset does not name must be at its default.
/// Values are compared as the parameters store them.
pub fn current_preset<P: Plugin>(params: &P::Params) -> Option<usize> {
    P::PRESETS.iter().position(|preset| {
        let mut matches = true;
        params.visit(&mut |param| {
            let wanted = preset
                .values
                .iter()
                .find(|(id, _)| *id == param.id())
                .map_or(param.default_plain(), |&(_, value)| value);
            let stored = param.stored_plain(wanted).unwrap_or(wanted);
            if param.plain() != stored {
                matches = false;
            }
        });
        matches
    })
}
