//! A latency and a tail that change while the plugin runs, as a CLAP host
//! hears of them (ADR 0033). A new latency is asked for with
//! `request_restart`; `latency.get` keeps answering the old one while the
//! plugin is active, and the next `activate` takes the new one and calls
//! `latency.changed`, the one place CLAP lets it. A new tail is told with
//! `tail.changed` and read back from `tail.get` at once.
//!
//! Every `unsafe` block in this file is a call across the C interface with
//! pointers the test owns and keeps alive for the duration of the call.
#![allow(clippy::undocumented_unsafe_blocks)]

use std::ffi::{CStr, c_char, c_void};
use std::ptr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use manguebyte_clap::clap_sys::audio_buffer::clap_audio_buffer;
use manguebyte_clap::clap_sys::entry::clap_plugin_entry;
use manguebyte_clap::clap_sys::events::{clap_input_events, clap_output_events};
use manguebyte_clap::clap_sys::ext::latency::{
    CLAP_EXT_LATENCY, clap_host_latency, clap_plugin_latency,
};
use manguebyte_clap::clap_sys::ext::tail::{CLAP_EXT_TAIL, clap_host_tail, clap_plugin_tail};
use manguebyte_clap::clap_sys::factory::plugin_factory::{
    CLAP_PLUGIN_FACTORY_ID, clap_plugin_factory,
};
use manguebyte_clap::clap_sys::host::clap_host;
use manguebyte_clap::clap_sys::plugin::clap_plugin;
use manguebyte_clap::clap_sys::process::clap_process;
use manguebyte_clap::clap_sys::version::CLAP_VERSION;
use manguebyte_clap::plugin_entry;
use manguebyte_core::AudioBuffer;
use manguebyte_dsp::{ProcessContext, ProcessSpec};
use manguebyte_params::{FloatParam, FloatRange, param_set};
use manguebyte_plugin::{AudioLayout, Plugin, PluginInfo, PluginKind, Tail};

struct ShiftParams {
    look: FloatParam,
}
param_set!(ShiftParams { look });

/// The parameters of the most recent `Shift`, for the test to turn.
static PARAMS: Mutex<Option<Arc<ShiftParams>>> = Mutex::new(None);
/// The plugins share the statics below, so tests run one at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// Latency of `look` frames, tail of twice that.
struct Shift {
    params: Arc<ShiftParams>,
}

impl Plugin for Shift {
    const INFO: PluginInfo = PluginInfo {
        id: "org.manguebyte.test.clap-shift",
        name: "Shift",
        vendor: "Manguebyte tests",
        version: "0.1.0",
        description: "Delays by a knob",
        kind: PluginKind::Effect,
    };
    const LAYOUT: AudioLayout = AudioLayout::STEREO_EFFECT;
    type Params = ShiftParams;

    fn new() -> Self {
        let params = Arc::new(ShiftParams {
            look: FloatParam::new("look", "Look", FloatRange::linear(0.0, 1_000.0), 10.0),
        });
        *PARAMS.lock().unwrap() = Some(Arc::clone(&params));
        Self { params }
    }
    fn params(&self) -> Arc<ShiftParams> {
        Arc::clone(&self.params)
    }
    fn prepare(&mut self, _: &ProcessSpec) {}
    fn process(&mut self, _: &mut AudioBuffer<f32>, _: &ProcessContext<'_, f32>) {}
    fn latency_samples(&self) -> usize {
        self.params.look.value() as usize
    }
    fn tail_samples(&self) -> Tail {
        Tail::Samples(2 * self.params.look.value() as usize)
    }
}

static RESTARTS: AtomicU32 = AtomicU32::new(0);
static TAIL_CHANGES: AtomicU32 = AtomicU32::new(0);
static LATENCY_CHANGES: AtomicU32 = AtomicU32::new(0);
/// Whether the host called `latency.changed` from inside `activate`, as
/// CLAP requires, set by the test around its own `activate` call.
static IN_ACTIVATE: AtomicU32 = AtomicU32::new(0);
static CHANGED_OUTSIDE_ACTIVATE: AtomicU32 = AtomicU32::new(0);

unsafe extern "C" fn host_restart(_: *const clap_host) {
    RESTARTS.fetch_add(1, Ordering::SeqCst);
}
unsafe extern "C" fn host_nothing(_: *const clap_host) {}
unsafe extern "C" fn host_tail_changed(_: *const clap_host) {
    TAIL_CHANGES.fetch_add(1, Ordering::SeqCst);
}

unsafe extern "C" fn host_latency_changed(_: *const clap_host) {
    LATENCY_CHANGES.fetch_add(1, Ordering::SeqCst);
    if IN_ACTIVATE.load(Ordering::SeqCst) == 0 {
        CHANGED_OUTSIDE_ACTIVATE.fetch_add(1, Ordering::SeqCst);
    }
}

static HOST_TAIL: clap_host_tail = clap_host_tail {
    changed: Some(host_tail_changed),
};
static HOST_LATENCY: clap_host_latency = clap_host_latency {
    changed: Some(host_latency_changed),
};

unsafe extern "C" fn host_get_extension(_: *const clap_host, id: *const c_char) -> *const c_void {
    let id = unsafe { CStr::from_ptr(id) };
    if id == CLAP_EXT_TAIL {
        ptr::from_ref(&HOST_TAIL).cast()
    } else if id == CLAP_EXT_LATENCY {
        ptr::from_ref(&HOST_LATENCY).cast()
    } else {
        ptr::null()
    }
}

unsafe extern "C" fn no_events_size(_: *const clap_input_events) -> u32 {
    0
}
unsafe extern "C" fn no_events_get(
    _: *const clap_input_events,
    _: u32,
) -> *const manguebyte_clap::clap_sys::events::clap_event_header {
    ptr::null()
}
unsafe extern "C" fn drop_event(
    _: *const clap_output_events,
    _: *const manguebyte_clap::clap_sys::events::clap_event_header,
) -> bool {
    true
}

struct Host {
    entry: clap_plugin_entry,
    plugin: *const clap_plugin,
    host: *mut clap_host,
}

impl Host {
    fn new(with_tail_extension: bool) -> Self {
        let entry = plugin_entry::<Shift>();
        let host = Box::into_raw(Box::new(clap_host {
            clap_version: CLAP_VERSION,
            host_data: ptr::null_mut(),
            name: c"test host".as_ptr(),
            vendor: c"Manguebyte".as_ptr(),
            url: c"".as_ptr(),
            version: c"1".as_ptr(),
            get_extension: Some(if with_tail_extension {
                host_get_extension
            } else {
                no_extensions
            }),
            request_restart: Some(host_restart),
            request_process: Some(host_nothing),
            request_callback: Some(host_nothing),
        }));
        unsafe {
            assert!(entry.init.unwrap()(c"/plugins/test.clap".as_ptr()));
            let factory = entry.get_factory.unwrap()(CLAP_PLUGIN_FACTORY_ID.as_ptr())
                .cast::<clap_plugin_factory>();
            let plugin = (*factory).create_plugin.unwrap()(
                factory,
                host,
                c"org.manguebyte.test.clap-shift".as_ptr(),
            );
            assert!(!plugin.is_null());
            assert!((*plugin).init.unwrap()(plugin));
            let this = Self {
                entry,
                plugin,
                host,
            };
            this.activate();
            this
        }
    }

    /// Activates the plugin and starts it, as a host does the first time
    /// and again after the restart the plugin asked for.
    fn activate(&self) {
        IN_ACTIVATE.store(1, Ordering::SeqCst);
        unsafe {
            assert!((*self.plugin).activate.unwrap()(
                self.plugin,
                48_000.0,
                1,
                64
            ));
        }
        IN_ACTIVATE.store(0, Ordering::SeqCst);
        unsafe { assert!((*self.plugin).start_processing.unwrap()(self.plugin)) };
    }

    /// What a host does to honour `request_restart`.
    fn restart(&self) {
        unsafe {
            (*self.plugin).stop_processing.unwrap()(self.plugin);
            (*self.plugin).deactivate.unwrap()(self.plugin);
        }
        self.activate();
    }

    fn latency(&self) -> u32 {
        unsafe {
            let ext = (*self.plugin).get_extension.unwrap()(self.plugin, CLAP_EXT_LATENCY.as_ptr())
                .cast::<clap_plugin_latency>();
            ((*ext).get.unwrap())(self.plugin)
        }
    }

    fn tail(&self) -> u32 {
        unsafe {
            let ext = (*self.plugin).get_extension.unwrap()(self.plugin, CLAP_EXT_TAIL.as_ptr())
                .cast::<clap_plugin_tail>();
            ((*ext).get.unwrap())(self.plugin)
        }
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
            try_push: Some(drop_event),
        };
        // One mutable pointer for both, taken once: a second borrow of the
        // array would invalidate the first.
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

unsafe extern "C" fn no_extensions(_: *const clap_host, _: *const c_char) -> *const c_void {
    ptr::null()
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

fn turn(frames: f32) {
    let params = PARAMS.lock().unwrap().clone().unwrap();
    params.look.set(frames);
}

#[test]
fn a_latency_that_moves_asks_for_a_restart_and_is_told_when_activated_again() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    RESTARTS.store(0, Ordering::SeqCst);
    LATENCY_CHANGES.store(0, Ordering::SeqCst);
    CHANGED_OUTSIDE_ACTIVATE.store(0, Ordering::SeqCst);
    let host = Host::new(true);
    assert_eq!(host.latency(), 10, "read when activated");
    // The host had been told no latency (zero) before the first activation.
    assert_eq!(LATENCY_CHANGES.load(Ordering::SeqCst), 1);

    host.block();
    host.block();
    assert_eq!(RESTARTS.load(Ordering::SeqCst), 0, "nothing moved");

    turn(100.0);
    host.block();
    assert_eq!(
        RESTARTS.load(Ordering::SeqCst),
        1,
        "one restart for the move"
    );
    assert_eq!(
        host.latency(),
        10,
        "while the plugin is active the latency is the one it was activated with"
    );
    assert_eq!(
        LATENCY_CHANGES.load(Ordering::SeqCst),
        1,
        "CLAP lets the plugin say so only while it is activated"
    );
    host.block();
    assert_eq!(
        RESTARTS.load(Ordering::SeqCst),
        1,
        "the same latency is not news"
    );

    host.restart();
    assert_eq!(host.latency(), 100, "read again at the next activate");
    assert_eq!(
        LATENCY_CHANGES.load(Ordering::SeqCst),
        2,
        "the host is told, once"
    );

    // Activated again with the latency it already had: nothing to tell.
    host.restart();
    assert_eq!(host.latency(), 100);
    assert_eq!(LATENCY_CHANGES.load(Ordering::SeqCst), 2);
    assert_eq!(RESTARTS.load(Ordering::SeqCst), 1);
    assert_eq!(
        CHANGED_OUTSIDE_ACTIVATE.load(Ordering::SeqCst),
        0,
        "`latency.changed` was called outside `activate`"
    );
}

#[test]
fn a_tail_that_moves_is_told_to_the_host_and_read_back_new() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    TAIL_CHANGES.store(0, Ordering::SeqCst);
    let host = Host::new(true);
    assert_eq!(host.tail(), 20);
    host.block();
    assert_eq!(TAIL_CHANGES.load(Ordering::SeqCst), 0);

    turn(50.0);
    host.block();
    assert_eq!(TAIL_CHANGES.load(Ordering::SeqCst), 1);
    assert_eq!(host.tail(), 100);
    host.block();
    assert_eq!(TAIL_CHANGES.load(Ordering::SeqCst), 1);
}

#[test]
fn a_host_without_the_tail_extension_still_reads_the_new_tail() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    let host = Host::new(false);
    turn(7.0);
    host.block();
    assert_eq!(host.tail(), 14);
}
