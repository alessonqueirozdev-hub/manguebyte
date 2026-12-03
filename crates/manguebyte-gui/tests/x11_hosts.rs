//! An editor that goes inside an X11 window, offered to hosts that give it
//! less than a loop to run from (ADR 0028, part 3), through the real CLAP
//! and VST 3 interfaces.
//!
//! The editor has no thread and no loop of its own on Linux: it runs from
//! its host's timers and descriptors. A host that offers neither is refused
//! at once, and a host that watches descriptors but gives no timers is
//! refused when the window has opened, since frames could never run. Both
//! leave nothing behind: the host is told `false` from `set_parent`
//! (CLAP) and from `attached` (VST 3), which is how those formats say an
//! editor did not open, and nothing stays registered with its loop or on
//! the server. The first needs no X server; the second does, for a window
//! to be made in, and is ignored unless asked for:
//!
//! ```sh
//! xvfb-run -a cargo test -p manguebyte-gui --test x11_hosts -- --ignored
//! ```
//!
//! Every `unsafe` block in this file is a call across the format's interface
//! with pointers the test owns and keeps alive for the duration of the call,
//! so the blocks are not commented one by one.
#![cfg(target_os = "linux")]
#![allow(clippy::undocumented_unsafe_blocks)]
#![allow(non_snake_case)]
// The bindings give enumerations a different integer type on Windows than
// elsewhere, so a cast needed on one platform is redundant on the other.
#![allow(clippy::unnecessary_cast)]

use std::cell::{Cell, RefCell};
use std::ffi::{CStr, c_char, c_void};
use std::ptr;
use std::rc::Rc;
use std::sync::Arc;

use manguebyte_clap::clap_sys::entry::clap_plugin_entry;
use manguebyte_clap::clap_sys::ext::gui::{
    CLAP_EXT_GUI, CLAP_WINDOW_API_X11, clap_host_gui, clap_plugin_gui, clap_window,
    clap_window_handle,
};
use manguebyte_clap::clap_sys::ext::posix_fd_support::{
    CLAP_EXT_POSIX_FD_SUPPORT, clap_host_posix_fd_support, clap_posix_fd_flags,
};
use manguebyte_clap::clap_sys::factory::plugin_factory::{
    CLAP_PLUGIN_FACTORY_ID, clap_plugin_factory,
};
use manguebyte_clap::clap_sys::host::clap_host;
use manguebyte_clap::clap_sys::plugin::clap_plugin;
use manguebyte_clap::clap_sys::version::CLAP_VERSION;
use manguebyte_clap::plugin_entry;
use manguebyte_core::AudioBuffer;
use manguebyte_dsp::{ProcessContext, ProcessSpec};
use manguebyte_gui::Editor;
use manguebyte_params::{FloatParam, FloatRange, param_set};
use manguebyte_plugin::editor::{EditorSpec, HostSize};
use manguebyte_plugin::{AudioLayout, Plugin, PluginInfo, PluginKind};
use manguebyte_ui::{IntoView, ParamHandle, column, knob, label};
use manguebyte_vst3::vst3::Steinberg::Linux::{
    IEventHandler, IRunLoop, IRunLoopTrait, ITimerHandler,
};
use manguebyte_vst3::vst3::Steinberg::Vst::{IComponent, IEditController, IEditControllerTrait};
use manguebyte_vst3::vst3::Steinberg::{
    IPlugFrame, IPlugFrameTrait, IPlugView, IPlugViewTrait, IPluginBaseTrait, IPluginFactory,
    IPluginFactoryTrait, ViewRect, kPlatformTypeX11EmbedWindowID, kResultFalse, kResultOk, tresult,
};
use manguebyte_vst3::vst3::{Class, ComPtr, ComWrapper, Interface};
use manguebyte_vst3::{class_id, plugin_factory};
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{ConnectionExt as _, CreateWindowAux, WindowClass};
use x11rb::rust_connection::RustConnection;

// --- The plugin: an editor of the system's own window, with no hook ----------

struct Params {
    gain: FloatParam,
}
param_set!(Params { gain });

struct Plain {
    params: Arc<Params>,
}

impl Plugin for Plain {
    const INFO: PluginInfo = PluginInfo {
        id: "org.manguebyte.test.x11-hosts",
        name: "X11 hosts test",
        vendor: "Manguebyte",
        version: "0.1.0",
        description: "An editor in the system's window",
        kind: PluginKind::Effect,
    };
    const LAYOUT: AudioLayout = AudioLayout {
        inputs: 0,
        outputs: 1,
        sidechain: 0,
    };
    type Params = Params;

    fn new() -> Self {
        Self {
            params: Arc::new(Params {
                gain: FloatParam::new("gain", "Gain", FloatRange::linear(0.0, 1.0), 0.5),
            }),
        }
    }

    fn params(&self) -> Arc<Params> {
        Arc::clone(&self.params)
    }

    fn prepare(&mut self, _: &ProcessSpec) {}

    fn process(&mut self, _: &mut AudioBuffer<f32>, _: &ProcessContext<'_, f32>) {}

    fn editor(&self) -> Option<Box<dyn EditorSpec>> {
        let params = Arc::clone(&self.params);
        Some(Box::new(Editor::new(HostSize::new(200, 120), move || {
            column((
                label("Plain").title(),
                knob(ParamHandle::new(Arc::clone(&params), |p| &p.gain)),
            ))
            .padding(8.0)
            .into_view()
        })))
    }
}

// --- A parent window on the server ---------------------------------------------

/// A window of the application's on the X server, for an editor to go in,
/// and its connection.
struct Parent {
    conn: RustConnection,
    id: u32,
}

impl Parent {
    fn new() -> Parent {
        let (conn, number) = RustConnection::connect(None).expect("an X server");
        let root = conn.setup().roots[number].root;
        let id = conn.generate_id().expect("an id");
        conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            id,
            root,
            0,
            0,
            300,
            200,
            0,
            WindowClass::INPUT_OUTPUT,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new().override_redirect(1),
        )
        .expect("request")
        .check()
        .expect("a parent window");
        conn.map_window(id).expect("request");
        Parent { conn, id }
    }

    /// The windows inside it, once the server has done what was asked.
    fn children(&self) -> usize {
        self.conn
            .query_tree(self.id)
            .expect("request")
            .reply()
            .expect("the parent exists")
            .children
            .len()
    }
}

// --- What a host offers ---------------------------------------------------------

/// How much of a loop a host offers its editor. (No host here gives timers.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Offer {
    Nothing,
    /// Descriptors, and no timers.
    Descriptors,
}

// --- CLAP ------------------------------------------------------------------------

/// The host's side of CLAP, counting what is registered.
struct ClapHost {
    offer: Offer,
    fds: Cell<i32>,
}

unsafe fn clap_state<'a>(host: *const clap_host) -> &'a ClapHost {
    unsafe { &*(*host).host_data.cast::<ClapHost>() }
}

unsafe extern "C" fn clap_get_extension(
    host: *const clap_host,
    id: *const c_char,
) -> *const c_void {
    let id = unsafe { CStr::from_ptr(id) };
    let state = unsafe { clap_state(host) };
    if id == CLAP_EXT_GUI {
        ptr::from_ref(&CLAP_HOST_GUI).cast()
    } else if id == CLAP_EXT_POSIX_FD_SUPPORT && state.offer == Offer::Descriptors {
        ptr::from_ref(&CLAP_HOST_FD).cast()
    } else {
        // Never `timer-support`: no host here gives timers.
        ptr::null()
    }
}

unsafe extern "C" fn clap_nothing(_: *const clap_host) {}

unsafe extern "C" fn clap_gui_hints_changed(_: *const clap_host) {}

unsafe extern "C" fn clap_gui_request_resize(_: *const clap_host, _: u32, _: u32) -> bool {
    true
}

unsafe extern "C" fn clap_gui_request_show_or_hide(_: *const clap_host) -> bool {
    false
}

unsafe extern "C" fn clap_gui_closed(_: *const clap_host, _: bool) {}

static CLAP_HOST_GUI: clap_host_gui = clap_host_gui {
    resize_hints_changed: Some(clap_gui_hints_changed),
    request_resize: Some(clap_gui_request_resize),
    request_show: Some(clap_gui_request_show_or_hide),
    request_hide: Some(clap_gui_request_show_or_hide),
    closed: Some(clap_gui_closed),
};

unsafe extern "C" fn clap_register_fd(
    host: *const clap_host,
    _: i32,
    _: clap_posix_fd_flags,
) -> bool {
    let state = unsafe { clap_state(host) };
    state.fds.set(state.fds.get() + 1);
    true
}

unsafe extern "C" fn clap_modify_fd(_: *const clap_host, _: i32, _: clap_posix_fd_flags) -> bool {
    true
}

unsafe extern "C" fn clap_unregister_fd(host: *const clap_host, _: i32) -> bool {
    let state = unsafe { clap_state(host) };
    state.fds.set(state.fds.get() - 1);
    true
}

static CLAP_HOST_FD: clap_host_posix_fd_support = clap_host_posix_fd_support {
    register_fd: Some(clap_register_fd),
    modify_fd: Some(clap_modify_fd),
    unregister_fd: Some(clap_unregister_fd),
};

/// A CLAP plugin in a host that offers `offer`, with the editor created and
/// ready for `set_parent`.
struct ClapSession {
    entry: clap_plugin_entry,
    state: *mut ClapHost,
    host: *mut clap_host,
    plugin: *const clap_plugin,
    gui: *const clap_plugin_gui,
}

impl ClapSession {
    fn new(offer: Offer) -> Self {
        let entry = plugin_entry::<Plain>();
        let state = Box::into_raw(Box::new(ClapHost {
            offer,
            fds: Cell::new(0),
        }));
        let host = Box::into_raw(Box::new(clap_host {
            clap_version: CLAP_VERSION,
            host_data: state.cast(),
            name: c"x11 hosts test".as_ptr(),
            vendor: c"Manguebyte".as_ptr(),
            url: c"".as_ptr(),
            version: c"1".as_ptr(),
            get_extension: Some(clap_get_extension),
            request_restart: Some(clap_nothing),
            request_process: Some(clap_nothing),
            request_callback: Some(clap_nothing),
        }));
        unsafe {
            assert!(entry.init.unwrap()(c"/plugins/x11-hosts.clap".as_ptr()));
            let factory = entry.get_factory.unwrap()(CLAP_PLUGIN_FACTORY_ID.as_ptr())
                .cast::<clap_plugin_factory>();
            let plugin = (*factory).create_plugin.unwrap()(
                factory,
                host,
                c"org.manguebyte.test.x11-hosts".as_ptr(),
            );
            assert!(!plugin.is_null());
            assert!((*plugin).init.unwrap()(plugin));
            let gui = (*plugin).get_extension.unwrap()(plugin, CLAP_EXT_GUI.as_ptr())
                .cast::<clap_plugin_gui>();
            assert!(!gui.is_null(), "the plugin offers a gui");
            Self {
                entry,
                state,
                host,
                plugin,
                gui,
            }
        }
    }

    /// How many descriptors the host is watching for the editor.
    fn registered(&self) -> i32 {
        unsafe { (*self.state).fds.get() }
    }

    /// Asks the editor to go inside the X window `id`, as a host does:
    /// `create`, then `set_parent`. Returns the answer of `set_parent`.
    fn set_parent(&self, id: u32) -> bool {
        unsafe {
            let gui = &*self.gui;
            assert!(gui.is_api_supported.unwrap()(
                self.plugin,
                CLAP_WINDOW_API_X11.as_ptr(),
                false
            ));
            assert!(gui.create.unwrap()(
                self.plugin,
                CLAP_WINDOW_API_X11.as_ptr(),
                false
            ));
            let window = clap_window {
                api: CLAP_WINDOW_API_X11.as_ptr(),
                specific: clap_window_handle { x11: id.into() },
            };
            gui.set_parent.unwrap()(self.plugin, &raw const window)
        }
    }

    fn destroy_editor(&self) {
        unsafe { (*self.gui).destroy.unwrap()(self.plugin) };
    }
}

impl Drop for ClapSession {
    fn drop(&mut self) {
        unsafe {
            (*self.plugin).destroy.unwrap()(self.plugin);
            self.entry.deinit.unwrap()();
            drop(Box::from_raw(self.host));
            drop(Box::from_raw(self.state));
        }
    }
}

#[test]
fn a_clap_host_with_no_loop_is_told_set_parent_failed_and_keeps_nothing() {
    let session = ClapSession::new(Offer::Nothing);
    // A window id that is no window of any server: the editor is refused
    // for the host's loop before any server is asked.
    assert!(!session.set_parent(0x0040_0001));
    assert_eq!(session.registered(), 0);
    // The host then destroys the editor, and may try again.
    session.destroy_editor();
    assert!(!session.set_parent(0x0040_0001));
    session.destroy_editor();
    assert_eq!(session.registered(), 0);
}

#[test]
#[ignore = "needs an X server: run under xvfb-run"]
fn a_clap_host_with_descriptors_and_no_timers_is_refused_and_keeps_nothing() {
    let parent = Parent::new();
    let session = ClapSession::new(Offer::Descriptors);
    for _ in 0..3 {
        assert!(!session.set_parent(parent.id));
        session.destroy_editor();
        // The window the editor made is gone, and its descriptor is let go.
        assert_eq!(session.registered(), 0);
        assert_eq!(parent.children(), 0);
    }
}

// --- VST 3 ---------------------------------------------------------------------------

/// The host's frame, with or without a run loop.
struct Frame;

impl Class for Frame {
    type Interfaces = (IPlugFrame,);
}

impl IPlugFrameTrait for Frame {
    unsafe fn resizeView(&self, _: *mut IPlugView, _: *mut ViewRect) -> tresult {
        kResultOk
    }
}

/// A frame that also answers for `IRunLoop`, and takes descriptors but no
/// timers.
struct LoopFrame {
    fds: Rc<Cell<i32>>,
    timers_asked: Rc<RefCell<u32>>,
}

impl Class for LoopFrame {
    type Interfaces = (IPlugFrame, IRunLoop);
}

impl IPlugFrameTrait for LoopFrame {
    unsafe fn resizeView(&self, _: *mut IPlugView, _: *mut ViewRect) -> tresult {
        kResultOk
    }
}

impl IRunLoopTrait for LoopFrame {
    unsafe fn registerEventHandler(&self, _: *mut IEventHandler, _: i32) -> tresult {
        self.fds.set(self.fds.get() + 1);
        kResultOk
    }

    unsafe fn unregisterEventHandler(&self, _: *mut IEventHandler) -> tresult {
        self.fds.set(self.fds.get() - 1);
        kResultOk
    }

    unsafe fn registerTimer(&self, _: *mut ITimerHandler, _: u64) -> tresult {
        *self.timers_asked.borrow_mut() += 1;
        kResultFalse
    }

    unsafe fn unregisterTimer(&self, _: *mut ITimerHandler) -> tresult {
        kResultOk
    }
}

fn iid<I: Interface>() -> *const c_char {
    I::IID.as_ptr().cast()
}

/// A plugin's component and its controller, as a host makes them.
fn vst3_controller() -> (ComPtr<IComponent>, ComPtr<IEditController>) {
    unsafe {
        let factory = ComPtr::<IPluginFactory>::from_raw(plugin_factory::<Plain>().cast()).unwrap();
        let class = class_id(<Plain as Plugin>::INFO.id);
        let mut object = ptr::null_mut();
        assert_eq!(
            factory.createInstance(class.as_ptr(), iid::<IComponent>(), &mut object),
            kResultOk
        );
        let component = ComPtr::<IComponent>::from_raw(object.cast()).unwrap();
        assert_eq!(component.initialize(ptr::null_mut()), kResultOk);
        let controller: ComPtr<IEditController> = component.cast().unwrap();
        (component, controller)
    }
}

/// Makes a view with `frame` and attaches it to the X window `id`.
fn vst3_attach(controller: &ComPtr<IEditController>, frame: *mut IPlugFrame, id: usize) -> tresult {
    unsafe {
        let view = ComPtr::<IPlugView>::from_raw(controller.createView(c"editor".as_ptr()))
            .expect("a view");
        assert_eq!(
            view.isPlatformTypeSupported(kPlatformTypeX11EmbedWindowID),
            kResultOk
        );
        assert_eq!(view.setFrame(frame), kResultOk);
        let result = view.attached(
            ptr::without_provenance_mut(id),
            kPlatformTypeX11EmbedWindowID,
        );
        if result == kResultOk {
            view.removed();
        }
        view.setFrame(ptr::null_mut());
        result
    }
}

#[test]
fn a_vst3_host_without_a_run_loop_is_told_attached_failed() {
    let (component, controller) = vst3_controller();
    let frame = ComWrapper::new(Frame);
    let pointer = frame.as_com_ref::<IPlugFrame>().unwrap().as_ptr();
    for _ in 0..3 {
        // No `IRunLoop` behind the frame: refused before any server is
        // asked about the window.
        assert_ne!(vst3_attach(&controller, pointer, 0x0040_0001), kResultOk);
    }
    unsafe { component.terminate() };
}

#[test]
#[ignore = "needs an X server: run under xvfb-run"]
fn a_vst3_host_with_descriptors_and_no_timers_is_told_attached_failed_and_keeps_nothing() {
    let parent = Parent::new();
    let (component, controller) = vst3_controller();
    let fds = Rc::new(Cell::new(0));
    let timers_asked = Rc::new(RefCell::new(0));
    let frame = ComWrapper::new(LoopFrame {
        fds: Rc::clone(&fds),
        timers_asked: Rc::clone(&timers_asked),
    });
    let pointer = frame.as_com_ref::<IPlugFrame>().unwrap().as_ptr();
    for round in 1..=3 {
        assert_ne!(
            vst3_attach(&controller, pointer, parent.id as usize),
            kResultOk
        );
        // The editor asked for its timer, was refused, and let go of what it
        // had registered and the window it had made.
        assert!(*timers_asked.borrow() >= round);
        assert_eq!(fds.get(), 0);
        assert_eq!(parent.children(), 0);
    }
    unsafe { component.terminate() };
}
