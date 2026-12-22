//! A plugin that renders on a pool, and a CLAP host that lends threads.
//!
//! As in `note_output.rs`, the test plays the host: it offers
//! `clap.thread-pool`, and its `request_exec` runs the plugin's `exec` on
//! threads of its own, as a real host's pool does, before it returns. The
//! plugin's pool has no workers of its own, so a job rendered off the audio
//! thread was rendered on a thread the host lent.
//!
//! Every `unsafe` block in this file is a call across the plugin interface
//! with pointers the test owns and keeps alive for the duration of the call.
#![allow(clippy::undocumented_unsafe_blocks)]

use std::ffi::{CStr, c_char, c_void};
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicPtr, AtomicU32, Ordering};
use std::thread::{self, ThreadId};

use manguebyte_clap::clap_sys::audio_buffer::clap_audio_buffer;
use manguebyte_clap::clap_sys::entry::clap_plugin_entry;
use manguebyte_clap::clap_sys::events::*;
use manguebyte_clap::clap_sys::ext::thread_pool::*;
use manguebyte_clap::clap_sys::factory::plugin_factory::{
    CLAP_PLUGIN_FACTORY_ID, clap_plugin_factory,
};
use manguebyte_clap::clap_sys::host::clap_host;
use manguebyte_clap::clap_sys::plugin::clap_plugin;
use manguebyte_clap::clap_sys::process::*;
use manguebyte_clap::clap_sys::version::CLAP_VERSION;
use manguebyte_clap::plugin_entry;
use manguebyte_core::AudioBuffer;
use manguebyte_core::pool::{Job, PoolConfig, RenderPool};
use manguebyte_dsp::{ProcessContext, ProcessSpec};
use manguebyte_params::param_set;
use manguebyte_plugin::{AudioLayout, HostThreads, Plugin, PluginInfo, PluginKind};

// --- The plugin under test -------------------------------------------------

const JOBS: usize = 4;

struct NoParams {}
param_set!(NoParams {});

/// A job that remembers which thread rendered it last.
#[derive(Default)]
struct Mark {
    thread: Option<ThreadId>,
}

impl Job for Mark {
    fn render(&mut self) {
        self.thread = Some(thread::current().id());
    }
}

/// Renders four jobs on a pool with no workers, asking the host for
/// threads, and writes into the first frame of the output how many were
/// rendered off the audio thread.
struct Fanout {
    params: Arc<NoParams>,
    threads: HostThreads,
    pool: Option<RenderPool<Mark>>,
}

impl Plugin for Fanout {
    const INFO: PluginInfo = PluginInfo {
        id: "org.manguebyte.test.fanout",
        name: "Fanout",
        vendor: "Manguebyte tests",
        version: "0.1.0",
        description: "Renders on the host's threads",
        kind: PluginKind::Instrument,
    };
    const LAYOUT: AudioLayout = AudioLayout::STEREO_INSTRUMENT;
    type Params = NoParams;

    fn new() -> Self {
        Self {
            params: Arc::new(NoParams {}),
            threads: HostThreads::new(),
            pool: None,
        }
    }
    fn params(&self) -> Arc<NoParams> {
        Arc::clone(&self.params)
    }
    fn host_threads(&self) -> Option<HostThreads> {
        Some(self.threads.clone())
    }
    fn prepare(&mut self, _: &ProcessSpec) {
        let pool = RenderPool::new(
            (0..JOBS).map(|_| Mark::default()).collect(),
            PoolConfig::with_workers(0),
        );
        let helper = pool.helper();
        self.threads.set_helper(move || helper.help());
        self.pool = Some(pool);
    }
    fn process(&mut self, buffer: &mut AudioBuffer<f32>, _: &ProcessContext<'_, f32>) {
        let Some(pool) = self.pool.as_mut() else {
            return;
        };
        let threads = &self.threads;
        let _ = pool.run_with(JOBS, |helpers| threads.request(helpers));
        let me = thread::current().id();
        let elsewhere = pool
            .rendered()
            .filter(|(_, mark)| mark.thread.is_some_and(|thread| thread != me))
            .count();
        let rendered = pool.rendered().count();
        buffer.channel_mut(0)[0] = elsewhere as f32;
        buffer.channel_mut(1)[0] = rendered as f32;
    }
}

static ENTRY: clap_plugin_entry = plugin_entry::<Fanout>();

// --- The host --------------------------------------------------------------

struct HostState {
    /// Whether the host has `clap.thread-pool`.
    lends: bool,
    /// The plugin, once it exists.
    plugin: AtomicPtr<clap_plugin>,
    /// How many times the plugin asked, and for how many tasks in all.
    requests: AtomicU32,
    tasks: AtomicU32,
}

struct PluginPtr(*const clap_plugin);

// SAFETY (of the test): the plugin's `exec` is callable from any thread.
unsafe impl Send for PluginPtr {}
unsafe impl Sync for PluginPtr {}

impl PluginPtr {
    fn get(&self) -> *const clap_plugin {
        self.0
    }
}

unsafe extern "C" fn request_exec(host: *const clap_host, tasks: u32) -> bool {
    unsafe {
        let state = &*(*host).host_data.cast::<HostState>();
        state.requests.fetch_add(1, Ordering::Relaxed);
        state.tasks.fetch_add(tasks, Ordering::Relaxed);
        let plugin = PluginPtr(state.plugin.load(Ordering::Acquire));
        let pool =
            (*plugin.get()).get_extension.unwrap()(plugin.get(), CLAP_EXT_THREAD_POOL.as_ptr())
                .cast::<clap_plugin_thread_pool>();
        assert!(!pool.is_null(), "the plugin offers clap.thread-pool");
        let exec = (*pool).exec.unwrap();
        // The host's own threads, each running one task, all done before
        // this returns, as `request_exec` promises.
        thread::scope(|scope| {
            for index in 0..tasks {
                let plugin = &plugin;
                scope.spawn(move || exec(plugin.get(), index));
            }
        });
    }
    true
}

static HOST_THREAD_POOL: clap_host_thread_pool = clap_host_thread_pool {
    request_exec: Some(request_exec),
};

unsafe extern "C" fn host_get_extension(
    host: *const clap_host,
    id: *const c_char,
) -> *const c_void {
    let state = unsafe { &*(*host).host_data.cast::<HostState>() };
    if unsafe { CStr::from_ptr(id) } == CLAP_EXT_THREAD_POOL && state.lends {
        ptr::from_ref(&HOST_THREAD_POOL).cast()
    } else {
        ptr::null()
    }
}
unsafe extern "C" fn host_request(_: *const clap_host) {}

unsafe extern "C" fn no_events_size(_: *const clap_input_events) -> u32 {
    0
}
unsafe extern "C" fn no_events_get(
    _: *const clap_input_events,
    _: u32,
) -> *const clap_event_header {
    ptr::null()
}
unsafe extern "C" fn drop_event(_: *const clap_output_events, _: *const clap_event_header) -> bool {
    true
}

struct Host {
    plugin: *const clap_plugin,
    host: *mut clap_host,
    state: *mut HostState,
}

impl Host {
    fn new(lends: bool) -> Self {
        let state = Box::into_raw(Box::new(HostState {
            lends,
            plugin: AtomicPtr::new(ptr::null_mut()),
            requests: AtomicU32::new(0),
            tasks: AtomicU32::new(0),
        }));
        let host = Box::into_raw(Box::new(clap_host {
            clap_version: CLAP_VERSION,
            host_data: state.cast(),
            name: c"test host".as_ptr(),
            vendor: c"Manguebyte".as_ptr(),
            url: c"".as_ptr(),
            version: c"1".as_ptr(),
            get_extension: Some(host_get_extension),
            request_restart: Some(host_request),
            request_process: Some(host_request),
            request_callback: Some(host_request),
        }));
        unsafe {
            assert!(ENTRY.init.unwrap()(c"/plugins/test.clap".as_ptr()));
            let factory = ENTRY.get_factory.unwrap()(CLAP_PLUGIN_FACTORY_ID.as_ptr())
                .cast::<clap_plugin_factory>();
            let plugin = (*factory).create_plugin.unwrap()(
                factory,
                host,
                c"org.manguebyte.test.fanout".as_ptr(),
            );
            assert!(!plugin.is_null());
            (*state).plugin.store(plugin.cast_mut(), Ordering::Release);
            assert!((*plugin).init.unwrap()(plugin));
            assert!((*plugin).activate.unwrap()(plugin, 48_000.0, 1, 32));
            assert!((*plugin).start_processing.unwrap()(plugin));
            Self {
                plugin,
                host,
                state,
            }
        }
    }

    fn state(&self) -> &HostState {
        unsafe { &*self.state }
    }

    /// One block; what the plugin wrote in the first frame of its two
    /// channels: jobs rendered off the audio thread, and jobs rendered.
    fn process(&self) -> (f32, f32) {
        let mut channels = vec![vec![0.0f32; 32]; 2];
        let mut pointers: Vec<*mut f32> = channels.iter_mut().map(|c| c.as_mut_ptr()).collect();
        let mut outputs = [clap_audio_buffer {
            data32: pointers.as_mut_ptr(),
            data64: ptr::null_mut(),
            channel_count: 2,
            latency: 0,
            constant_mask: 0,
        }];
        let input = clap_input_events {
            ctx: ptr::null_mut(),
            size: Some(no_events_size),
            get: Some(no_events_get),
        };
        let output = clap_output_events {
            ctx: ptr::null_mut(),
            try_push: Some(drop_event),
        };
        let process = clap_process {
            steady_time: -1,
            frames_count: 32,
            transport: ptr::null(),
            audio_inputs: ptr::null(),
            audio_outputs: outputs.as_mut_ptr(),
            audio_inputs_count: 0,
            audio_outputs_count: 1,
            in_events: &raw const input,
            out_events: &raw const output,
        };
        let status = unsafe { (*self.plugin).process.unwrap()(self.plugin, &raw const process) };
        assert_eq!(status, CLAP_PROCESS_CONTINUE);
        (channels[0][0], channels[1][0])
    }

    fn has_thread_pool(&self) -> bool {
        unsafe {
            !(*self.plugin).get_extension.unwrap()(self.plugin, CLAP_EXT_THREAD_POOL.as_ptr())
                .is_null()
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        unsafe {
            (*self.plugin).stop_processing.unwrap()(self.plugin);
            (*self.plugin).deactivate.unwrap()(self.plugin);
            (*self.plugin).destroy.unwrap()(self.plugin);
            ENTRY.deinit.unwrap()();
            drop(Box::from_raw(self.host));
            drop(Box::from_raw(self.state));
        }
    }
}

#[test]
fn a_plugin_that_wants_the_hosts_threads_offers_the_extension() {
    assert!(Host::new(true).has_thread_pool());
}

#[test]
fn the_jobs_of_a_block_render_on_the_threads_the_host_lends() {
    let host = Host::new(true);
    for block in 1..=3u32 {
        let (elsewhere, rendered) = host.process();
        assert_eq!(rendered as usize, JOBS, "block {block}");
        assert_eq!(elsewhere as usize, JOBS, "block {block}");
        assert_eq!(host.state().requests.load(Ordering::Relaxed), block);
    }
    // One task for each job beyond the audio thread's own.
    assert_eq!(
        host.state().tasks.load(Ordering::Relaxed),
        3 * (JOBS as u32 - 1)
    );
}

#[test]
fn a_host_with_no_thread_pool_leaves_the_work_to_the_audio_thread() {
    let host = Host::new(false);
    let (elsewhere, rendered) = host.process();
    assert_eq!(rendered as usize, JOBS);
    assert_eq!(elsewhere, 0.0);
    assert_eq!(host.state().requests.load(Ordering::Relaxed), 0);
}
