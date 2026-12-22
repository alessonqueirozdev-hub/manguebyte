//! Factory presets in a standalone plugin: loading one reaches the plugin
//! in the next block as parameter events, and the state saved afterwards
//! is an ordinary one that gives the same preset back. Against the headless
//! backend, so no sound card is opened.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use manguebyte_core::{AudioBuffer, ParamId};
use manguebyte_devices::{DeviceManager, Direction, MockBackend};
use manguebyte_dsp::event::EventKind;
use manguebyte_dsp::{ProcessContext, ProcessSpec};
use manguebyte_params::{FloatParam, FloatRange, Param, param_set};
use manguebyte_plugin::{AudioLayout, Plugin, PluginInfo, PluginKind, Preset, PresetError};
use manguebyte_standalone::{Standalone, StandaloneError, StandaloneOptions};

struct Params {
    level: FloatParam,
    tone: FloatParam,
    /// Every parameter event the plugin was given, with the number of the
    /// block it came in.
    heard: Mutex<Vec<(u64, ParamId, f64)>>,
    blocks: AtomicU64,
}
param_set!(Params { level, tone });

/// Records the parameter events it is given.
struct Recorder(Arc<Params>);

const PRESETS: &[Preset] = &[
    Preset::new("Init", &[]),
    Preset::new("Loud", &[("level", 0.9)]),
    Preset::new("Dim", &[("level", 0.1), ("tone", 0.75)]),
];

fn new_params() -> Arc<Params> {
    Arc::new(Params {
        level: FloatParam::new("level", "Level", FloatRange::linear(0.0, 1.0), 0.5),
        tone: FloatParam::new("tone", "Tone", FloatRange::linear(0.0, 1.0), 0.25),
        heard: Mutex::new(Vec::new()),
        blocks: AtomicU64::new(0),
    })
}

impl Plugin for Recorder {
    const INFO: PluginInfo = PluginInfo {
        id: "org.manguebyte.test.standalone-presets",
        name: "Recorder",
        vendor: "Manguebyte tests",
        version: "0.1.0",
        description: "Records its parameter events",
        kind: PluginKind::Instrument,
    };
    const LAYOUT: AudioLayout = AudioLayout::STEREO_INSTRUMENT;
    const PRESETS: &'static [Preset] = PRESETS;
    type Params = Params;

    fn new() -> Self {
        Self(new_params())
    }
    fn params(&self) -> Arc<Params> {
        Arc::clone(&self.0)
    }
    fn prepare(&mut self, _: &ProcessSpec) {}
    fn process(&mut self, _: &mut AudioBuffer<f32>, context: &ProcessContext<'_, f32>) {
        let block = self.0.blocks.fetch_add(1, Ordering::Relaxed);
        for event in context.events {
            if let EventKind::ParamValue { param, value } = event.kind {
                self.0.heard.lock().unwrap().push((block, param, value));
            }
        }
    }
}

/// A plugin whose preset names a parameter it does not have.
struct Broken(Arc<Params>);

impl Plugin for Broken {
    const INFO: PluginInfo = PluginInfo {
        id: "org.manguebyte.test.standalone-broken-presets",
        name: "Broken",
        vendor: "Manguebyte tests",
        version: "0.1.0",
        description: "Has a preset that sets nothing it has",
        kind: PluginKind::Instrument,
    };
    const LAYOUT: AudioLayout = AudioLayout::STEREO_INSTRUMENT;
    const PRESETS: &'static [Preset] = &[Preset::new("Bad", &[("missing", 1.0)])];
    type Params = Params;

    fn new() -> Self {
        Self(new_params())
    }
    fn params(&self) -> Arc<Params> {
        Arc::clone(&self.0)
    }
    fn prepare(&mut self, _: &ProcessSpec) {}
    fn process(&mut self, _: &mut AudioBuffer<f32>, _: &ProcessContext<'_, f32>) {}
}

fn studio() -> MockBackend {
    let mock = MockBackend::new();
    mock.add_device(
        Direction::Output,
        MockBackend::device("speakers", "Speakers", 2, 48_000),
    );
    mock
}

fn start<P: Plugin>(mock: &MockBackend) -> Result<Standalone<P>, StandaloneError> {
    let mut manager = DeviceManager::headless(mock);
    manager.set_crossfade(Duration::ZERO);
    Standalone::<P>::start_on(manager, StandaloneOptions::default())
}

/// Plays one block, and returns the number it was.
fn play(mock: &MockBackend, app: &Standalone<Recorder>) -> u64 {
    let before = app.params().blocks.load(Ordering::Relaxed);
    let mut block = [0.0f32; 2 * 64];
    assert!(mock.render_on("speakers", &mut block));
    let after = app.params().blocks.load(Ordering::Relaxed);
    assert_eq!(
        after,
        before + 1,
        "one block of the plugin per block played"
    );
    before
}

/// The events heard since the last call, as parameter and value.
fn heard(app: &Standalone<Recorder>) -> Vec<(u64, ParamId, f64)> {
    std::mem::take(&mut *app.params().heard.lock().unwrap())
}

#[test]
fn a_standalone_lists_its_presets_and_knows_the_one_it_holds() {
    let mock = studio();
    let app = start::<Recorder>(&mock).unwrap();
    assert_eq!(app.presets(), PRESETS);
    // The defaults are what "Init" says, so that is the one it holds.
    assert_eq!(app.current_preset(), Some(0));
    app.params().level.set_plain(0.3);
    assert_eq!(app.current_preset(), None);
    app.load_preset(2).unwrap();
    assert_eq!(app.current_preset(), Some(2));
}

#[test]
fn a_preset_reaches_the_plugin_in_the_next_block_as_parameter_events() {
    let mock = studio();
    let app = start::<Recorder>(&mock).unwrap();
    let first = play(&mock, &app);
    heard(&app);

    app.load_preset(2).unwrap();
    let next = play(&mock, &app);
    assert_eq!(next, first + 1);
    let events = heard(&app);
    let level = app.params().level.param_id();
    let tone = app.params().tone.param_id();
    let mut got: Vec<(u64, ParamId, f64)> = events;
    got.sort_by_key(|&(_, param, _)| param.0);
    let mut expected = vec![(next, level, 0.1f32 as f64), (next, tone, 0.75)];
    expected.sort_by_key(|&(_, param, _)| param.0);
    assert_eq!(got, expected, "both values, in the first block after");

    // A preset gives every parameter it does not name its default, so that
    // "Loud" brings the tone back to 0.25 though it names only the level.
    app.load_preset(1).unwrap();
    let after = play(&mock, &app);
    let mut got = heard(&app);
    got.sort_by_key(|&(_, param, _)| param.0);
    let mut expected = vec![(after, level, 0.9f32 as f64), (after, tone, 0.25)];
    expected.sort_by_key(|&(_, param, _)| param.0);
    assert_eq!(got, expected);

    // Loading what is already held says nothing, and a block with no change
    // has no events.
    app.load_preset(1).unwrap();
    play(&mock, &app);
    assert_eq!(heard(&app), []);
}

#[test]
fn a_preset_that_does_not_exist_changes_nothing() {
    let mock = studio();
    let app = start::<Recorder>(&mock).unwrap();
    app.load_preset(2).unwrap();
    play(&mock, &app);
    heard(&app);
    assert_eq!(app.load_preset(3), Err(PresetError::NoSuchPreset(3)));
    play(&mock, &app);
    assert_eq!(heard(&app), []);
    assert_eq!(app.current_preset(), Some(2));
}

#[test]
fn the_saved_state_gives_the_preset_back() {
    let mock = studio();
    let app = start::<Recorder>(&mock).unwrap();
    app.load_preset(2).unwrap();
    let saved = app.save_state();
    // Nothing of the preset itself is stored, only the values.
    assert!(!saved.contains("Dim"), "{saved}");

    // The headless backend runs one stream at a time.
    drop(app);
    let again = start::<Recorder>(&mock).unwrap();
    assert_eq!(again.current_preset(), Some(0));
    again.load_state(&saved).unwrap();
    assert_eq!(again.current_preset(), Some(2));
    assert_eq!(again.params().level.plain(), f64::from(0.1f32));
    assert_eq!(again.params().tone.plain(), 0.75);

    // A knob moved afterwards is no longer any preset, and the state saved
    // then is the plain one, which still loads.
    again.params().tone.set_plain(0.5);
    assert_eq!(again.current_preset(), None);
    let edited = again.save_state();
    drop(again);
    let third = start::<Recorder>(&mock).unwrap();
    third.load_state(&edited).unwrap();
    assert_eq!(third.current_preset(), None);
    assert_eq!(third.params().tone.plain(), 0.5);
}

#[test]
fn a_plugin_whose_preset_names_no_parameter_does_not_start() {
    let mock = studio();
    match start::<Broken>(&mock) {
        Err(StandaloneError::InvalidPlugin(reason)) => {
            assert!(reason.contains("\"missing\""), "{reason}");
        }
        Err(other) => panic!("wrong error: {other}"),
        Ok(_) => panic!("it should not start"),
    }
}
