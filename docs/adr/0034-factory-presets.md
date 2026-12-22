# ADR 0034: Factory presets

Status: accepted, 2026-12-22

## Context

A plugin could not say that it ships sounds. Hosts have a browser for
them in every format: CLAP's preset discovery and `preset-load`, VST 3's
program lists with a program-change parameter, Audio Units' factory presets,
LV2's `pset:Preset` resources, and the standalone runner has a menu to
write. JUCE's analogue is `AudioProcessor::getNumPrograms`,
`getProgramName` and `setCurrentProgram`, which every plugin implements by
hand and which the wrappers then translate.

The framework already has state: every parameter's value, saved by
identifier as text (`save_state`, ADR 0008 for extra state). A preset must
not become a second kind of state with its own storage, version and
migration.

## Decision

**1. A preset is a set of parameter values.** `Plugin::PRESETS` lists
`Preset { name, values }`, each value a parameter identifier and a value in
the parameter's own unit. Nothing else: no code to run, no extra state.
A parameter a preset does not name goes to its default when the preset is
loaded, so a preset sounds the same whatever was set before it.

**2. Loading writes the parameters.** `apply_preset::<P>` stores the
values as an editor or a restored state does. It is safe from any thread
and allocates nothing (it walks the parameters and writes atomics). The
plugin hears of it in its next block as parameter events, through the
same watcher as every other change made behind the host's back (ADR 0003,
ADR 0005); a preset change is therefore not sample accurate and does not
claim to be.

**3. The state saved afterwards is the ordinary state.** A host that saves
the plugin after a preset was loaded saves the values; there is no "current
preset" stored. `current_preset::<P>` recognises a preset again by
comparing values, so a preset an edit has touched is no longer shown as
current, and a state restored on another machine shows the same preset
name.

**4. Each format shows them its own way**, in the wrappers:

- CLAP: a preset-discovery factory with one provider and one plugin
  location (`CLAP_PRESET_DISCOVERY_LOCATION_PLUGIN`), the `load_key` being
  the preset's index, and the `preset-load` extension.
- VST 3: `IUnitInfo` with the root unit and one program list, and a
  program-change parameter (`kIsProgramChange`) whose normalized value
  picks the preset. A point for it in `process` is applied before the
  block's other changes. Choosing the preset loaded last again loads
  nothing, as does the choice a host sends back after a state was restored
  (the program the parameter reported then): a host that sends every value
  again, to restore a project or start a render, would otherwise undo what
  a person edited since. The last loaded is kept apart from the last
  chosen, which `setParamNormalized` writes before the block that carries
  the choice. A restored state sets both to what the parameter then reports,
  so that a state equal to a preset, edited afterwards, goes on reporting
  that preset and not the instance's first. To get a preset back after
  editing it, choose another and then it.
- Audio Units: `kAudioUnitProperty_FactoryPresets`, and
  `kAudioUnitProperty_PresentPreset` applies a factory preset.
- LV2: `pset:Preset` resources in a presets file of the bundle, a value for
  every control port, so loading is deterministic.
- Standalone: `presets`, `load_preset`, `current_preset`.
- `Harness`: the same three, and it refuses a plugin whose presets name a
  parameter it does not have.

**5. Checked when the plugin is made.** `validate_presets` finds a preset
with no name or one that names a missing parameter; the harness panics on
it, as for invalid parameters, so a typo is a failing test.

## Consequences

- A plugin writes its sounds once, as data, and shows up in every host's
  browser.
- User presets are the host's: the host saves and restores state, which
  carries the values.
- A preset cannot set anything that is not a parameter. A plugin whose
  sound is a loaded file keeps that in its extra state (ADR 0008) and
  offers a preset only for the parameters.
- The names are `&'static str`, so a plugin whose presets come from files
  cannot declare them yet.

## Alternatives not taken

- **A `fn set_program(&mut self, index)` on the plugin, as JUCE.** It runs
  on whatever thread the host calls and needs a way to reach the audio
  thread; writing parameters needs none.
- **Storing the preset's index in the state.** It goes stale the moment a
  knob moves, and the values already say it.
