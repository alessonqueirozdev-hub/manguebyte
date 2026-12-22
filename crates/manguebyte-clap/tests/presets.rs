//! Factory presets as a CLAP host meets them: the preset discovery factory
//! that lists them, and `preset-load`, which loads one (ADR 0034). The test
//! plays the host through the C interface.
//!
//! Every `unsafe` block in this file is a call across that interface with
//! pointers the test owns and keeps alive for the duration of the call.
#![allow(clippy::undocumented_unsafe_blocks)]

use std::ffi::{CStr, CString, c_char, c_void};
use std::ptr;
use std::sync::{Arc, Mutex};

use manguebyte_clap::clap_sys::audio_buffer::clap_audio_buffer;
use manguebyte_clap::clap_sys::entry::clap_plugin_entry;
use manguebyte_clap::clap_sys::events::{clap_event_header, clap_input_events, clap_output_events};
use manguebyte_clap::clap_sys::ext::params::{
    CLAP_EXT_PARAMS, CLAP_PARAM_RESCAN_VALUES, clap_host_params, clap_param_rescan_flags,
    clap_plugin_params,
};
use manguebyte_clap::clap_sys::ext::preset_load::{
    CLAP_EXT_PRESET_LOAD, CLAP_EXT_PRESET_LOAD_COMPAT, clap_host_preset_load,
    clap_plugin_preset_load,
};
use manguebyte_clap::clap_sys::ext::state::{CLAP_EXT_STATE, clap_plugin_state};
use manguebyte_clap::clap_sys::factory::plugin_factory::{
    CLAP_PLUGIN_FACTORY_ID, clap_plugin_factory,
};
use manguebyte_clap::clap_sys::factory::preset_discovery::{
    CLAP_PRESET_DISCOVERY_FACTORY_ID, CLAP_PRESET_DISCOVERY_FACTORY_ID_COMPAT,
    CLAP_PRESET_DISCOVERY_IS_FACTORY_CONTENT, CLAP_PRESET_DISCOVERY_LOCATION_FILE,
    CLAP_PRESET_DISCOVERY_LOCATION_PLUGIN, clap_preset_discovery_factory,
    clap_preset_discovery_indexer, clap_preset_discovery_location,
    clap_preset_discovery_metadata_receiver,
};
use manguebyte_clap::clap_sys::host::clap_host;
use manguebyte_clap::clap_sys::plugin::clap_plugin;
use manguebyte_clap::clap_sys::process::clap_process;
use manguebyte_clap::clap_sys::stream::{clap_istream, clap_ostream};
use manguebyte_clap::clap_sys::universal_plugin_id::clap_universal_plugin_id;
use manguebyte_clap::clap_sys::version::CLAP_VERSION;
use manguebyte_clap::plugin_entry;
use manguebyte_core::{AudioBuffer, ParamId};
use manguebyte_dsp::event::EventKind;
use manguebyte_dsp::{ProcessContext, ProcessSpec};
use manguebyte_params::{FloatParam, FloatRange, param_set};
use manguebyte_plugin::{AudioLayout, Plugin, PluginInfo, PluginKind, Preset};

const CUTOFF: ParamId = ParamId::from_name("cutoff");
const MIX: ParamId = ParamId::from_name("mix");

struct VoiceParams {
    cutoff: FloatParam,
    mix: FloatParam,
}
param_set!(VoiceParams { cutoff, mix });

fn voice_params() -> VoiceParams {
    VoiceParams {
        cutoff: FloatParam::new("cutoff", "Cutoff", FloatRange::linear(0.0, 1_000.0), 100.0),
        mix: FloatParam::new("mix", "Mix", FloatRange::linear(0.0, 1.0), 0.5),
    }
}

/// The parameters of the most recent `Voice` and `Plain`, for the test to
/// turn as an editor would.
static VOICE: Mutex<Option<Arc<VoiceParams>>> = Mutex::new(None);
/// What `Voice` was told by events in the last blocks: parameter, frame and
/// value.
static SEEN: Mutex<Vec<(ParamId, u32, f64)>> = Mutex::new(Vec::new());
/// The host's side is shared by every test, so they run one at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// Has three presets.
struct Voice {
    params: Arc<VoiceParams>,
}

impl Plugin for Voice {
    const INFO: PluginInfo = PluginInfo {
        id: "org.manguebyte.test.clap-voice",
        name: "Voice",
        vendor: "Manguebyte tests",
        version: "0.1.0",
        description: "Has presets",
        kind: PluginKind::Effect,
    };
    const LAYOUT: AudioLayout = AudioLayout::STEREO_EFFECT;
    const PRESETS: &'static [Preset] = &[
        Preset::new("Init", &[]),
        Preset::new("Bright", &[("cutoff", 800.0)]),
        Preset::new("Dark pad", &[("cutoff", 200.0), ("mix", 0.9)]),
    ];
    type Params = VoiceParams;

    fn new() -> Self {
        let params = Arc::new(voice_params());
        *VOICE.lock().unwrap() = Some(Arc::clone(&params));
        Self { params }
    }
    fn params(&self) -> Arc<VoiceParams> {
        Arc::clone(&self.params)
    }
    fn prepare(&mut self, _: &ProcessSpec) {}
    fn process(&mut self, _: &mut AudioBuffer<f32>, context: &ProcessContext<'_, f32>) {
        let mut seen = SEEN.lock().unwrap();
        for event in context.events {
            if let EventKind::ParamValue { param, value } = event.kind {
                seen.push((param, event.offset, value));
            }
        }
    }
}

/// The same, without presets.
struct Plain {
    params: Arc<VoiceParams>,
}

impl Plugin for Plain {
    const INFO: PluginInfo = PluginInfo {
        id: "org.manguebyte.test.clap-plain",
        name: "Plain",
        vendor: "Manguebyte tests",
        version: "0.1.0",
        description: "Has none",
        kind: PluginKind::Effect,
    };
    const LAYOUT: AudioLayout = AudioLayout::STEREO_EFFECT;
    type Params = VoiceParams;

    fn new() -> Self {
        Self {
            params: Arc::new(voice_params()),
        }
    }
    fn params(&self) -> Arc<VoiceParams> {
        Arc::clone(&self.params)
    }
    fn prepare(&mut self, _: &ProcessSpec) {}
    fn process(&mut self, _: &mut AudioBuffer<f32>, _: &ProcessContext<'_, f32>) {}
}

/// A plugin whose preset names a parameter it does not have.
struct Broken;

impl Plugin for Broken {
    const INFO: PluginInfo = PluginInfo {
        id: "org.manguebyte.test.clap-broken",
        name: "Broken",
        vendor: "Manguebyte tests",
        version: "0.1.0",
        description: "Has a wrong preset",
        kind: PluginKind::Effect,
    };
    const LAYOUT: AudioLayout = AudioLayout::STEREO_EFFECT;
    const PRESETS: &'static [Preset] = &[Preset::new("Wrong", &[("nothing", 1.0)])];
    type Params = VoiceParams;

    fn new() -> Self {
        Self
    }
    fn params(&self) -> Arc<VoiceParams> {
        Arc::new(voice_params())
    }
    fn prepare(&mut self, _: &ProcessSpec) {}
    fn process(&mut self, _: &mut AudioBuffer<f32>, _: &ProcessContext<'_, f32>) {}
}

// --- The host -----------------------------------------------------------

/// What the host was told.
#[derive(Default)]
struct HostLog {
    rescans: Vec<u32>,
    /// Kind, location and key of each `loaded` call.
    loaded: Vec<(u32, Option<String>, Option<String>)>,
    /// The message of each `on_error` call.
    errors: Vec<String>,
    /// Events the plugin pushed to the host in `process`.
    pushed: u32,
}

static LOG: Mutex<HostLog> = Mutex::new(HostLog {
    rescans: Vec::new(),
    loaded: Vec::new(),
    errors: Vec::new(),
    pushed: 0,
});

fn text(pointer: *const c_char) -> Option<String> {
    (!pointer.is_null()).then(|| {
        unsafe { CStr::from_ptr(pointer) }
            .to_str()
            .unwrap()
            .to_owned()
    })
}

unsafe extern "C" fn host_rescan(_: *const clap_host, flags: clap_param_rescan_flags) {
    LOG.lock().unwrap().rescans.push(flags);
}
unsafe extern "C" fn host_clear(_: *const clap_host, _: u32, _: u32) {}
unsafe extern "C" fn host_request_flush(_: *const clap_host) {}

static HOST_PARAMS: clap_host_params = clap_host_params {
    rescan: Some(host_rescan),
    clear: Some(host_clear),
    request_flush: Some(host_request_flush),
};

unsafe extern "C" fn host_loaded(
    _: *const clap_host,
    kind: u32,
    location: *const c_char,
    key: *const c_char,
) {
    LOG.lock()
        .unwrap()
        .loaded
        .push((kind, text(location), text(key)));
}

unsafe extern "C" fn host_on_error(
    _: *const clap_host,
    _: u32,
    _: *const c_char,
    _: *const c_char,
    _: i32,
    message: *const c_char,
) {
    LOG.lock().unwrap().errors.push(text(message).unwrap());
}

static HOST_PRESET_LOAD: clap_host_preset_load = clap_host_preset_load {
    on_error: Some(host_on_error),
    loaded: Some(host_loaded),
};

unsafe extern "C" fn host_get_extension(_: *const clap_host, id: *const c_char) -> *const c_void {
    let id = unsafe { CStr::from_ptr(id) };
    if id == CLAP_EXT_PARAMS {
        ptr::from_ref(&HOST_PARAMS).cast()
    } else if id == CLAP_EXT_PRESET_LOAD {
        ptr::from_ref(&HOST_PRESET_LOAD).cast()
    } else {
        ptr::null()
    }
}

unsafe extern "C" fn no_extensions(_: *const clap_host, _: *const c_char) -> *const c_void {
    ptr::null()
}
unsafe extern "C" fn host_nothing(_: *const clap_host) {}

unsafe extern "C" fn no_events_size(_: *const clap_input_events) -> u32 {
    0
}
unsafe extern "C" fn no_events_get(
    _: *const clap_input_events,
    _: u32,
) -> *const clap_event_header {
    ptr::null()
}
unsafe extern "C" fn count_event(
    _: *const clap_output_events,
    _: *const clap_event_header,
) -> bool {
    LOG.lock().unwrap().pushed += 1;
    true
}

unsafe extern "C" fn stream_write(
    stream: *const clap_ostream,
    buffer: *const c_void,
    size: u64,
) -> i64 {
    let bytes = unsafe { &mut *(*stream).ctx.cast::<Vec<u8>>() };
    bytes.extend_from_slice(unsafe {
        std::slice::from_raw_parts(buffer.cast::<u8>(), size as usize)
    });
    size as i64
}

unsafe extern "C" fn stream_read(
    stream: *const clap_istream,
    buffer: *mut c_void,
    size: u64,
) -> i64 {
    let (bytes, position) = unsafe { &mut *(*stream).ctx.cast::<(Vec<u8>, usize)>() };
    let count = (size as usize).min(bytes.len() - *position);
    unsafe { ptr::copy_nonoverlapping(bytes[*position..].as_ptr(), buffer.cast::<u8>(), count) };
    *position += count;
    count as i64
}

/// One plugin created through the entry point, as a host does.
struct Host {
    entry: clap_plugin_entry,
    plugin: *const clap_plugin,
    host: *mut clap_host,
}

impl Host {
    fn new(entry: clap_plugin_entry, id: &str, with_preset_extension: bool) -> Self {
        let host = Box::into_raw(Box::new(clap_host {
            clap_version: CLAP_VERSION,
            host_data: ptr::null_mut(),
            name: c"test host".as_ptr(),
            vendor: c"Manguebyte".as_ptr(),
            url: c"".as_ptr(),
            version: c"1".as_ptr(),
            get_extension: Some(if with_preset_extension {
                host_get_extension
            } else {
                no_extensions
            }),
            request_restart: Some(host_nothing),
            request_process: Some(host_nothing),
            request_callback: Some(host_nothing),
        }));
        let id = CString::new(id).unwrap();
        unsafe {
            assert!(entry.init.unwrap()(c"/plugins/test.clap".as_ptr()));
            let factory = entry.get_factory.unwrap()(CLAP_PLUGIN_FACTORY_ID.as_ptr())
                .cast::<clap_plugin_factory>();
            let plugin = (*factory).create_plugin.unwrap()(factory, host, id.as_ptr());
            assert!(!plugin.is_null());
            assert!((*plugin).init.unwrap()(plugin));
            assert!((*plugin).activate.unwrap()(plugin, 48_000.0, 1, 64));
            assert!((*plugin).start_processing.unwrap()(plugin));
            Self {
                entry,
                plugin,
                host,
            }
        }
    }

    fn extension<T>(&self, id: &CStr) -> Option<&T> {
        unsafe {
            (*self.plugin).get_extension.unwrap()(self.plugin, id.as_ptr())
                .cast::<T>()
                .as_ref()
        }
    }

    /// `preset-load.from_location` with a plugin location and `key`.
    fn load_key(&self, key: &str) -> bool {
        let load: &clap_plugin_preset_load = self.extension(CLAP_EXT_PRESET_LOAD).unwrap();
        let key = CString::new(key).unwrap();
        unsafe {
            load.from_location.unwrap()(
                self.plugin,
                CLAP_PRESET_DISCOVERY_LOCATION_PLUGIN,
                ptr::null(),
                key.as_ptr(),
            )
        }
    }

    fn load_preset(&self, index: usize) -> bool {
        self.load_key(&index.to_string())
    }

    /// The position `params.get_value` reports for a parameter.
    fn value(&self, id: ParamId) -> f64 {
        let params: &clap_plugin_params = self.extension(CLAP_EXT_PARAMS).unwrap();
        let mut value = f64::NAN;
        assert!(unsafe { params.get_value.unwrap()(self.plugin, id.0, &raw mut value) });
        value
    }

    fn save(&self) -> Vec<u8> {
        let state: &clap_plugin_state = self.extension(CLAP_EXT_STATE).unwrap();
        let mut bytes: Vec<u8> = Vec::new();
        let stream = clap_ostream {
            ctx: (&raw mut bytes).cast(),
            write: Some(stream_write),
        };
        assert!(unsafe { state.save.unwrap()(self.plugin, &raw const stream) });
        bytes
    }

    fn load_state(&self, bytes: &[u8]) -> bool {
        let state: &clap_plugin_state = self.extension(CLAP_EXT_STATE).unwrap();
        let mut source = (bytes.to_vec(), 0usize);
        let stream = clap_istream {
            ctx: (&raw mut source).cast(),
            read: Some(stream_read),
        };
        unsafe { state.load.unwrap()(self.plugin, &raw const stream) }
    }

    /// Processes one silent stereo block of 32 frames.
    fn block(&self) {
        let mut channels = [vec![0.0f32; 32], vec![0.0f32; 32]];
        let mut pointers: Vec<*mut f32> = channels.iter_mut().map(|c| c.as_mut_ptr()).collect();
        let port = clap_audio_buffer {
            data32: pointers.as_mut_ptr(),
            data64: ptr::null_mut(),
            channel_count: 2,
            latency: 0,
            constant_mask: 0,
        };
        let mut ports = [port];
        let input = clap_input_events {
            ctx: ptr::null_mut(),
            size: Some(no_events_size),
            get: Some(no_events_get),
        };
        let output = clap_output_events {
            ctx: ptr::null_mut(),
            try_push: Some(count_event),
        };
        // One mutable pointer for both, taken once.
        let ports = ports.as_mut_ptr();
        let process = clap_process {
            steady_time: -1,
            frames_count: 32,
            transport: ptr::null(),
            audio_inputs: ports.cast_const(),
            audio_outputs: ports,
            audio_inputs_count: 1,
            audio_outputs_count: 1,
            in_events: &raw const input,
            out_events: &raw const output,
        };
        unsafe { (*self.plugin).process.unwrap()(self.plugin, &raw const process) };
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        unsafe {
            (*self.plugin).stop_processing.unwrap()(self.plugin);
            (*self.plugin).deactivate.unwrap()(self.plugin);
            (*self.plugin).destroy.unwrap()(self.plugin);
            self.entry.deinit.unwrap()();
            drop(Box::from_raw(self.host));
        }
    }
}

fn clear_log() {
    *LOG.lock().unwrap() = HostLog::default();
    SEEN.lock().unwrap().clear();
}

fn voice() -> Host {
    Host::new(
        plugin_entry::<Voice>(),
        "org.manguebyte.test.clap-voice",
        true,
    )
}

fn voice_params_now() -> Arc<VoiceParams> {
    VOICE.lock().unwrap().clone().unwrap()
}

// --- The discovery factory -------------------------------------------------

/// What a fake indexer was told.
#[derive(Default)]
struct Declared {
    locations: Vec<(u32, String, u32, Option<String>)>,
}

unsafe extern "C" fn declare_location(
    indexer: *const clap_preset_discovery_indexer,
    location: *const clap_preset_discovery_location,
) -> bool {
    let declared = unsafe { &mut *(*indexer).indexer_data.cast::<Declared>() };
    let location = unsafe { &*location };
    declared.locations.push((
        location.flags,
        text(location.name).unwrap(),
        location.kind,
        text(location.location),
    ));
    true
}

/// A preset as a receiver heard it: name, load key, plugin ids and flags.
type Listed = (String, String, Vec<(String, String)>, u32);

/// What a fake receiver was told about each preset.
#[derive(Default)]
struct Received {
    /// Name and load key of each preset, with its plugin ids and flags.
    presets: Vec<Listed>,
}

unsafe fn received<'a>(
    receiver: *const clap_preset_discovery_metadata_receiver,
) -> &'a mut Received {
    unsafe { &mut *(*receiver).receiver_data.cast::<Received>() }
}

unsafe extern "C" fn begin_preset(
    receiver: *const clap_preset_discovery_metadata_receiver,
    name: *const c_char,
    key: *const c_char,
) -> bool {
    unsafe { received(receiver) }.presets.push((
        text(name).unwrap(),
        text(key).unwrap(),
        Vec::new(),
        0,
    ));
    true
}

unsafe extern "C" fn add_plugin_id(
    receiver: *const clap_preset_discovery_metadata_receiver,
    id: *const clap_universal_plugin_id,
) {
    let id = unsafe { &*id };
    let last = unsafe { received(receiver) }.presets.last_mut().unwrap();
    last.2.push((text(id.abi).unwrap(), text(id.id).unwrap()));
}

unsafe extern "C" fn set_flags(
    receiver: *const clap_preset_discovery_metadata_receiver,
    flags: u32,
) {
    unsafe { received(receiver) }.presets.last_mut().unwrap().3 = flags;
}

fn discovery_factory<P: Plugin>() -> *const clap_preset_discovery_factory {
    let entry = plugin_entry::<P>();
    unsafe {
        let factory = entry.get_factory.unwrap()(CLAP_PRESET_DISCOVERY_FACTORY_ID.as_ptr())
            .cast::<clap_preset_discovery_factory>();
        let compat = entry.get_factory.unwrap()(CLAP_PRESET_DISCOVERY_FACTORY_ID_COMPAT.as_ptr())
            .cast::<clap_preset_discovery_factory>();
        assert_eq!(factory, compat, "both ids give the same factory");
        factory
    }
}

#[test]
fn only_a_plugin_with_presets_has_a_discovery_factory() {
    assert!(!discovery_factory::<Voice>().is_null());
    assert!(discovery_factory::<Plain>().is_null());
}

#[test]
fn the_provider_lists_the_presets_with_their_indices_as_load_keys() {
    let factory = unsafe { &*discovery_factory::<Voice>() };
    unsafe {
        assert_eq!(factory.count.unwrap()(factory), 1);
        assert!(factory.get_descriptor.unwrap()(factory, 1).is_null());
        let descriptor = &*factory.get_descriptor.unwrap()(factory, 0);
        assert_eq!(
            text(descriptor.id).unwrap(),
            "org.manguebyte.test.clap-voice.factory-presets"
        );
        assert_eq!(text(descriptor.name).unwrap(), "Voice factory presets");
        assert_eq!(text(descriptor.vendor).unwrap(), "Manguebyte tests");

        let mut declared = Declared::default();
        let indexer = clap_preset_discovery_indexer {
            clap_version: CLAP_VERSION,
            name: c"indexer".as_ptr(),
            vendor: c"".as_ptr(),
            url: c"".as_ptr(),
            version: c"1".as_ptr(),
            indexer_data: (&raw mut declared).cast(),
            declare_filetype: None,
            declare_location: Some(declare_location),
            declare_soundpack: None,
            get_extension: None,
        };
        // Another plugin's provider is not ours to create.
        assert!(
            factory.create.unwrap()(factory, &raw const indexer, c"org.other.presets".as_ptr())
                .is_null()
        );
        let provider = factory.create.unwrap()(factory, &raw const indexer, descriptor.id);
        assert!(!provider.is_null());
        let provider = &*provider;
        assert!(provider.init.unwrap()(provider));
        assert_eq!(
            declared.locations,
            [(
                CLAP_PRESET_DISCOVERY_IS_FACTORY_CONTENT,
                "Factory presets".to_owned(),
                CLAP_PRESET_DISCOVERY_LOCATION_PLUGIN,
                None
            )]
        );

        let mut got = Received::default();
        let receiver = clap_preset_discovery_metadata_receiver {
            receiver_data: (&raw mut got).cast(),
            on_error: None,
            begin_preset: Some(begin_preset),
            add_plugin_id: Some(add_plugin_id),
            set_soundpack_id: None,
            set_flags: Some(set_flags),
            add_creator: None,
            set_description: None,
            set_timestamps: None,
            add_feature: None,
            add_extra_info: None,
        };
        assert!(provider.get_metadata.unwrap()(
            provider,
            CLAP_PRESET_DISCOVERY_LOCATION_PLUGIN,
            ptr::null(),
            &raw const receiver
        ));
        let expected: Vec<Listed> = ["Init", "Bright", "Dark pad"]
            .iter()
            .enumerate()
            .map(|(index, name)| {
                (
                    (*name).to_owned(),
                    index.to_string(),
                    vec![(
                        "clap".to_owned(),
                        "org.manguebyte.test.clap-voice".to_owned(),
                    )],
                    CLAP_PRESET_DISCOVERY_IS_FACTORY_CONTENT,
                )
            })
            .collect();
        assert_eq!(got.presets, expected);

        // Files are not ours: there are none.
        let mut none = Received::default();
        let receiver = clap_preset_discovery_metadata_receiver {
            receiver_data: (&raw mut none).cast(),
            ..receiver
        };
        assert!(!provider.get_metadata.unwrap()(
            provider,
            CLAP_PRESET_DISCOVERY_LOCATION_FILE,
            c"/presets/a.preset".as_ptr(),
            &raw const receiver
        ));
        assert!(none.presets.is_empty());

        provider.destroy.unwrap()(provider);
    }
}

#[test]
fn a_plugin_whose_preset_names_a_missing_parameter_is_not_created() {
    let entry = plugin_entry::<Broken>();
    let host = clap_host {
        clap_version: CLAP_VERSION,
        host_data: ptr::null_mut(),
        name: c"test host".as_ptr(),
        vendor: c"".as_ptr(),
        url: c"".as_ptr(),
        version: c"1".as_ptr(),
        get_extension: Some(no_extensions),
        request_restart: Some(host_nothing),
        request_process: Some(host_nothing),
        request_callback: Some(host_nothing),
    };
    unsafe {
        let factory = entry.get_factory.unwrap()(CLAP_PLUGIN_FACTORY_ID.as_ptr())
            .cast::<clap_plugin_factory>();
        let plugin = (*factory).create_plugin.unwrap()(
            factory,
            &raw const host,
            c"org.manguebyte.test.clap-broken".as_ptr(),
        );
        assert!(plugin.is_null());
    }
}

// --- Loading ------------------------------------------------------------

#[test]
fn only_a_plugin_with_presets_offers_preset_load() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    let with = voice();
    assert!(
        with.extension::<clap_plugin_preset_load>(CLAP_EXT_PRESET_LOAD)
            .is_some()
    );
    assert!(
        with.extension::<clap_plugin_preset_load>(CLAP_EXT_PRESET_LOAD_COMPAT)
            .is_some()
    );
    let without = Host::new(
        plugin_entry::<Plain>(),
        "org.manguebyte.test.clap-plain",
        true,
    );
    assert!(
        without
            .extension::<clap_plugin_preset_load>(CLAP_EXT_PRESET_LOAD)
            .is_none()
    );
    assert!(
        without
            .extension::<clap_plugin_preset_load>(CLAP_EXT_PRESET_LOAD_COMPAT)
            .is_none()
    );
}

#[test]
fn loading_a_preset_sets_its_values_and_the_rest_go_to_their_defaults() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    let host = voice();
    // Something an editor set, which preset 1 does not name.
    voice_params_now().mix.set(0.9);
    voice_params_now().cutoff.set(5.0);

    assert!(host.load_preset(1));
    assert!((host.value(CUTOFF) - 0.8).abs() < 1e-6);
    assert!(
        (host.value(MIX) - 0.5).abs() < 1e-6,
        "an unnamed parameter returns to its default"
    );

    assert!(host.load_preset(2));
    assert!((host.value(CUTOFF) - 0.2).abs() < 1e-6);
    assert!((host.value(MIX) - 0.9).abs() < 1e-6);

    assert!(host.load_preset(0), "an empty preset is all defaults");
    assert!((host.value(CUTOFF) - 0.1).abs() < 1e-6);
    assert!((host.value(MIX) - 0.5).abs() < 1e-6);
}

#[test]
fn a_loaded_preset_is_in_the_saved_state_and_is_recognised_again() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    let host = voice();
    assert!(host.load_preset(2));
    let saved = host.save();
    assert!(host.load_preset(1));
    assert!((host.value(CUTOFF) - 0.8).abs() < 1e-6);

    // The state is the ordinary one: restoring it brings the preset back.
    assert!(host.load_state(&saved));
    assert!((host.value(CUTOFF) - 0.2).abs() < 1e-6);
    assert!((host.value(MIX) - 0.9).abs() < 1e-6);
    assert_eq!(
        manguebyte_plugin::current_preset::<Voice>(&voice_params_now()),
        Some(2)
    );
}

#[test]
fn the_host_is_told_to_read_the_values_and_that_the_preset_loaded() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    let host = voice();
    clear_log();
    assert!(host.load_preset(2));
    {
        let log = LOG.lock().unwrap();
        assert_eq!(log.rescans, [CLAP_PARAM_RESCAN_VALUES]);
        assert_eq!(
            log.loaded,
            [(
                CLAP_PRESET_DISCOVERY_LOCATION_PLUGIN,
                None,
                Some("2".to_owned())
            )]
        );
        assert!(log.errors.is_empty());
    }

    // The plugin hears the new values as events, on frame 0 of the next
    // block; the host, which did the loading, is not sent them back.
    host.block();
    let seen = SEEN.lock().unwrap().clone();
    assert!(
        seen.contains(&(CUTOFF, 0, 200.0)),
        "the plugin saw {seen:?}"
    );
    assert!(
        seen.contains(&(MIX, 0, f64::from(0.9f32))),
        "the plugin saw {seen:?}"
    );
    assert_eq!(LOG.lock().unwrap().pushed, 0, "values were sent back");
}

#[test]
fn a_bad_key_is_refused_and_the_host_is_told() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    let host = voice();
    voice_params_now().cutoff.set(321.0);
    clear_log();

    for key in ["3", "-1", "+1", "", "one", "1 ", "99999999999999999999999"] {
        assert!(!host.load_key(key), "key {key:?} was accepted");
    }
    let load: &clap_plugin_preset_load = host.extension(CLAP_EXT_PRESET_LOAD).unwrap();
    unsafe {
        assert!(!load.from_location.unwrap()(
            host.plugin,
            CLAP_PRESET_DISCOVERY_LOCATION_PLUGIN,
            ptr::null(),
            ptr::null()
        ));
        assert!(!load.from_location.unwrap()(
            host.plugin,
            CLAP_PRESET_DISCOVERY_LOCATION_FILE,
            c"/x.preset".as_ptr(),
            c"0".as_ptr()
        ));
    }
    let log = LOG.lock().unwrap();
    assert_eq!(log.errors.len(), 9, "each refusal was reported");
    assert!(log.loaded.is_empty());
    assert!(log.rescans.is_empty(), "a refused load asked for a rescan");
    assert_eq!(voice_params_now().cutoff.value(), 321.0, "nothing changed");
}

#[test]
fn a_host_without_preset_load_still_has_its_presets_loaded() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    let host = Host::new(
        plugin_entry::<Voice>(),
        "org.manguebyte.test.clap-voice",
        false,
    );
    clear_log();
    assert!(host.load_preset(1));
    assert!((host.value(CUTOFF) - 0.8).abs() < 1e-6);
    assert!(!host.load_preset(7), "a bad key is still refused");
}

#[test]
fn a_plugin_without_presets_is_unchanged() {
    // Its factory list, extensions and parameters are what they were.
    let entry = plugin_entry::<Plain>();
    unsafe {
        let unknown = entry.get_factory.unwrap()(c"clap.not-a-factory".as_ptr());
        assert!(unknown.is_null());
    }
    assert!(discovery_factory::<Plain>().is_null());
}
