//! A plugin that tells its host when a note's voice has ended, as a CLAP
//! host gets it: a `CLAP_EVENT_NOTE_END` on the output event list, with the
//! note's id, channel and key, and no use of the heap in `process`.
//!
//! As in `note_output.rs`, the test plays the host. Every `unsafe` block in
//! this file is a call across the plugin interface with pointers the test
//! owns and keeps alive for the duration of the call.
#![allow(clippy::undocumented_unsafe_blocks)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::ffi::{c_char, c_void};
use std::ptr;
use std::sync::Arc;

use manguebyte_clap::clap_sys::audio_buffer::clap_audio_buffer;
use manguebyte_clap::clap_sys::entry::clap_plugin_entry;
use manguebyte_clap::clap_sys::events::*;
use manguebyte_clap::clap_sys::ext::note_ports::*;
use manguebyte_clap::clap_sys::factory::plugin_factory::{
    CLAP_PLUGIN_FACTORY_ID, clap_plugin_factory,
};
use manguebyte_clap::clap_sys::host::clap_host;
use manguebyte_clap::clap_sys::plugin::clap_plugin;
use manguebyte_clap::clap_sys::process::*;
use manguebyte_clap::clap_sys::version::CLAP_VERSION;
use manguebyte_clap::plugin_entry;
use manguebyte_core::AudioBuffer;
use manguebyte_dsp::event::EventKind;
use manguebyte_dsp::{ProcessContext, ProcessSpec};
use manguebyte_params::param_set;
use manguebyte_plugin::output::OutputBuffer;
use manguebyte_plugin::{AudioLayout, Plugin, PluginInfo, PluginKind};

// --- Watching the heap ---------------------------------------------------

thread_local! {
    static IN_PROCESS: Cell<bool> = const { Cell::new(false) };
    static HEAP_CALLS: Cell<usize> = const { Cell::new(0) };
}

struct CountingAllocator;

impl CountingAllocator {
    fn record() {
        let _ = IN_PROCESS.try_with(|watching| {
            if watching.get() {
                let _ = HEAP_CALLS.try_with(|calls| calls.set(calls.get() + 1));
            }
        });
    }
}

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        Self::record();
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        Self::record();
        unsafe { System.dealloc(pointer, layout) }
    }
    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        Self::record();
        unsafe { System.realloc(pointer, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

// --- The plugin under test -------------------------------------------------

struct NoParams {}
param_set!(NoParams {});

/// Says a note's voice has ended on the frame its note-off arrives, and
/// sends no notes of its own: `NOTE_OUTPUT` stays off.
struct Ender(Arc<NoParams>);

impl Plugin for Ender {
    const INFO: PluginInfo = PluginInfo {
        id: "org.manguebyte.test.ender",
        name: "Ender",
        vendor: "Manguebyte tests",
        version: "0.1.0",
        description: "Tells its host when a note has ended",
        kind: PluginKind::Instrument,
    };
    const LAYOUT: AudioLayout = AudioLayout::STEREO_INSTRUMENT;
    const NOTE_ENDS: bool = true;
    type Params = NoParams;

    fn new() -> Self {
        Self(Arc::new(NoParams {}))
    }
    fn params(&self) -> Arc<NoParams> {
        Arc::clone(&self.0)
    }
    fn prepare(&mut self, _: &ProcessSpec) {}
    fn process(&mut self, buffer: &mut AudioBuffer<f32>, context: &ProcessContext<'_, f32>) {
        self.process_with_output(buffer, context, &mut OutputBuffer::new());
    }
    fn process_with_output(
        &mut self,
        _: &mut AudioBuffer<f32>,
        context: &ProcessContext<'_, f32>,
        output: &mut OutputBuffer,
    ) {
        for event in context.events {
            if let EventKind::NoteOff { note, .. } = event.kind {
                output.note_end(event.offset, note);
            }
        }
    }
}

static ENTRY: clap_plugin_entry = plugin_entry::<Ender>();

// --- The host --------------------------------------------------------------

unsafe extern "C" fn host_get_extension(_: *const clap_host, _: *const c_char) -> *const c_void {
    ptr::null()
}
unsafe extern "C" fn host_request(_: *const clap_host) {}

/// One event the plugin pushed: `(time, type, note id, channel, key)`.
type Got = (u32, u16, i32, i16, i16);

unsafe extern "C" fn notes_size(list: *const clap_input_events) -> u32 {
    unsafe { (*(*list).ctx.cast::<Vec<clap_event_note>>()).len() as u32 }
}
unsafe extern "C" fn notes_get(
    list: *const clap_input_events,
    index: u32,
) -> *const clap_event_header {
    unsafe {
        ptr::from_ref(&(&(*(*list).ctx.cast::<Vec<clap_event_note>>()))[index as usize]).cast()
    }
}
unsafe extern "C" fn events_push(
    list: *const clap_output_events,
    event: *const clap_event_header,
) -> bool {
    unsafe {
        let got = &mut *(*list).ctx.cast::<Vec<Got>>();
        if matches!(
            (*event).type_,
            CLAP_EVENT_NOTE_ON | CLAP_EVENT_NOTE_OFF | CLAP_EVENT_NOTE_END | CLAP_EVENT_NOTE_CHOKE
        ) {
            assert_eq!((*event).size as usize, size_of::<clap_event_note>());
            let note = &*event.cast::<clap_event_note>();
            got.push((
                (*event).time,
                (*event).type_,
                note.note_id,
                note.channel,
                note.key,
            ));
        }
    }
    true
}

struct Host {
    plugin: *const clap_plugin,
    host: *mut clap_host,
}

impl Host {
    fn new() -> Self {
        let host = Box::into_raw(Box::new(clap_host {
            clap_version: CLAP_VERSION,
            host_data: ptr::null_mut(),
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
                c"org.manguebyte.test.ender".as_ptr(),
            );
            assert!(!plugin.is_null());
            assert!((*plugin).init.unwrap()(plugin));
            assert!((*plugin).activate.unwrap()(plugin, 48_000.0, 1, 32));
            assert!((*plugin).start_processing.unwrap()(plugin));
            Self { plugin, host }
        }
    }

    fn note_port(&self, is_input: bool) -> Option<clap_note_port_info> {
        unsafe {
            let ports =
                (*self.plugin).get_extension.unwrap()(self.plugin, CLAP_EXT_NOTE_PORTS.as_ptr())
                    .cast::<clap_plugin_note_ports>()
                    .as_ref()?;
            if ports.count.unwrap()(self.plugin, is_input) != 1 {
                return None;
            }
            let mut info: clap_note_port_info = std::mem::zeroed();
            ports.get.unwrap()(self.plugin, 0, is_input, &raw mut info).then_some(info)
        }
    }

    /// Processes one block of `frames` frames with these events in, as
    /// `(time, type, note id, channel, key)`, and returns what came out and
    /// how often the plugin used the heap.
    fn process(&self, frames: u32, notes: &[(u32, u16, i32, i16, i16)]) -> (Vec<Got>, usize) {
        let mut channels = vec![vec![0.0f32; frames as usize]; 2];
        let mut pointers: Vec<*mut f32> = channels.iter_mut().map(|c| c.as_mut_ptr()).collect();
        let port = clap_audio_buffer {
            data32: pointers.as_mut_ptr(),
            data64: ptr::null_mut(),
            channel_count: 2,
            latency: 0,
            constant_mask: 0,
        };
        let mut outputs = [port];
        let mut sent: Vec<clap_event_note> = notes
            .iter()
            .map(|&(time, type_, note_id, channel, key)| clap_event_note {
                header: clap_event_header {
                    size: size_of::<clap_event_note>() as u32,
                    time,
                    space_id: CLAP_CORE_EVENT_SPACE_ID,
                    type_,
                    flags: 0,
                },
                note_id,
                port_index: 0,
                channel,
                key,
                velocity: 0.5,
            })
            .collect();
        let input = clap_input_events {
            ctx: (&raw mut sent).cast(),
            size: Some(notes_size),
            get: Some(notes_get),
        };
        let mut got: Vec<Got> = Vec::with_capacity(64);
        let output = clap_output_events {
            ctx: (&raw mut got).cast(),
            try_push: Some(events_push),
        };
        let ports = outputs.as_mut_ptr();
        let process = clap_process {
            steady_time: -1,
            frames_count: frames,
            transport: ptr::null(),
            audio_inputs: ports.cast_const(),
            audio_outputs: ports,
            audio_inputs_count: 0,
            audio_outputs_count: 1,
            in_events: &raw const input,
            out_events: &raw const output,
        };
        HEAP_CALLS.with(|calls| calls.set(0));
        IN_PROCESS.with(|watching| watching.set(true));
        let status = unsafe { (*self.plugin).process.unwrap()(self.plugin, &raw const process) };
        IN_PROCESS.with(|watching| watching.set(false));
        assert_eq!(status, CLAP_PROCESS_CONTINUE);
        (got, HEAP_CALLS.with(Cell::get))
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
        }
    }
}

#[test]
fn a_plugin_that_ends_notes_has_an_output_note_port_for_the_host_to_hear_it_on() {
    let host = Host::new();
    assert!(host.note_port(false).is_some());
    assert!(host.note_port(true).is_some());
}

#[test]
fn the_host_gets_a_note_end_with_the_notes_id_channel_and_key() {
    let host = Host::new();
    let (got, heap) = host.process(
        16,
        &[
            (1, CLAP_EVENT_NOTE_ON, 41, 2, 60),
            (9, CLAP_EVENT_NOTE_OFF, 41, 2, 60),
            (12, CLAP_EVENT_NOTE_OFF, -1, 0, 72),
        ],
    );
    assert_eq!(heap, 0, "sending a note end used the heap");
    assert_eq!(
        got,
        [
            (9, CLAP_EVENT_NOTE_END, 41, 2, 60),
            (12, CLAP_EVENT_NOTE_END, -1, 0, 72),
        ]
    );
}

#[test]
fn a_block_with_no_note_off_sends_no_note_end() {
    let host = Host::new();
    let (got, heap) = host.process(16, &[(1, CLAP_EVENT_NOTE_ON, 5, 0, 60)]);
    assert_eq!(heap, 0);
    assert!(got.is_empty());
}
