//! Factory presets for CLAP: the preset discovery factory, which lists them,
//! and the `preset-load` extension, which loads one (ADR 0034).
//!
//! A preset is nothing but parameter values, so there is no preset format to
//! parse and no file to read. The discovery factory has one provider per
//! plugin, with one location of the `plugin` kind, "Factory presets", and
//! each preset's load key is its index in [`Plugin::PRESETS`] written in
//! decimal. Loading writes the parameters through
//! [`apply_preset`](manguebyte_plugin::apply_preset), then tells the host the
//! way a state load does: it is asked to read every value again, and the
//! audio side hears the changes as parameter events on the next block.
//!
//! Both are offered only by a plugin with presets; one without sees no
//! change.

use std::any::TypeId;
use std::ffi::{CStr, CString, c_char, c_void};
use std::marker::PhantomData;
use std::ptr;
use std::sync::Mutex;

use clap_sys::ext::params::CLAP_PARAM_RESCAN_VALUES;
use clap_sys::ext::preset_load::clap_plugin_preset_load;
use clap_sys::factory::preset_discovery::{
    CLAP_PRESET_DISCOVERY_IS_FACTORY_CONTENT, CLAP_PRESET_DISCOVERY_LOCATION_PLUGIN,
    clap_preset_discovery_factory, clap_preset_discovery_indexer, clap_preset_discovery_location,
    clap_preset_discovery_location_kind, clap_preset_discovery_metadata_receiver,
    clap_preset_discovery_provider, clap_preset_discovery_provider_descriptor,
};
use clap_sys::plugin::clap_plugin;
use clap_sys::universal_plugin_id::clap_universal_plugin_id;
use clap_sys::version::CLAP_VERSION;
use manguebyte_plugin::{Plugin, apply_preset, plugin_info};

use super::{descriptor, guard, instance, leak_c_string, rescan_params};

/// The name of the one location the provider declares.
const LOCATION_NAME: &CStr = c"Factory presets";

/// The tables of function pointers a plugin with presets hands to the host.
pub(super) struct PresetVtables<P>(PhantomData<P>);

impl<P: Plugin> PresetVtables<P> {
    pub(super) const FACTORY: &'static clap_preset_discovery_factory =
        &clap_preset_discovery_factory {
            count: Some(factory_count),
            get_descriptor: Some(factory_descriptor::<P>),
            create: Some(factory_create::<P>),
        };
    pub(super) const LOAD: &'static clap_plugin_preset_load = &clap_plugin_preset_load {
        from_location: Some(load_from_location::<P>),
    };
}

// --- Discovery ----------------------------------------------------------

static PROVIDER_DESCRIPTORS: Mutex<
    Vec<(TypeId, &'static clap_preset_discovery_provider_descriptor)>,
> = Mutex::new(Vec::new());

/// The descriptor of `P`'s provider, built once and kept for the rest of the
/// program, like the plugin's own descriptor. Its strings are leaked, once
/// per plugin type.
fn provider_descriptor<P: Plugin>() -> &'static clap_preset_discovery_provider_descriptor {
    let mut all = PROVIDER_DESCRIPTORS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let key = TypeId::of::<P>();
    if let Some(&(_, found)) = all.iter().find(|(id, _)| *id == key) {
        return found;
    }
    let info = plugin_info::<P>();
    let built: &'static clap_preset_discovery_provider_descriptor =
        Box::leak(Box::new(clap_preset_discovery_provider_descriptor {
            clap_version: CLAP_VERSION,
            id: leak_c_string(&provider_id::<P>()),
            name: leak_c_string(&format!("{} factory presets", info.name)),
            vendor: leak_c_string(info.vendor),
        }));
    all.push((key, built));
    built
}

/// The id of `P`'s provider: the plugin's id and `.factory-presets`.
fn provider_id<P: Plugin>() -> String {
    format!("{}.factory-presets", plugin_info::<P>().id)
}

unsafe extern "C" fn factory_count(_factory: *const clap_preset_discovery_factory) -> u32 {
    1
}

unsafe extern "C" fn factory_descriptor<P: Plugin>(
    _factory: *const clap_preset_discovery_factory,
    index: u32,
) -> *const clap_preset_discovery_provider_descriptor {
    guard(ptr::null(), || match index {
        0 => ptr::from_ref(provider_descriptor::<P>()),
        _ => ptr::null(),
    })
}

/// A provider as the host holds it. `clap` is first, so the host's pointer
/// to it is a pointer to the whole, which `destroy` frees.
#[repr(C)]
struct Provider<P> {
    clap: clap_preset_discovery_provider,
    /// The host's indexer, which CLAP keeps valid until `destroy`.
    indexer: *const clap_preset_discovery_indexer,
    plugin: PhantomData<fn() -> P>,
}

unsafe extern "C" fn factory_create<P: Plugin>(
    _factory: *const clap_preset_discovery_factory,
    indexer: *const clap_preset_discovery_indexer,
    provider_id_wanted: *const c_char,
) -> *const clap_preset_discovery_provider {
    guard(ptr::null(), || {
        if indexer.is_null() || provider_id_wanted.is_null() {
            return ptr::null();
        }
        // SAFETY: the host passes a NUL-terminated id, valid for the call.
        let wanted = unsafe { CStr::from_ptr(provider_id_wanted) };
        if wanted.to_bytes() != provider_id::<P>().as_bytes() {
            return ptr::null();
        }
        let provider = Box::into_raw(Box::new(Provider::<P> {
            clap: clap_preset_discovery_provider {
                desc: provider_descriptor::<P>(),
                provider_data: ptr::null_mut(),
                init: Some(provider_init::<P>),
                destroy: Some(provider_destroy::<P>),
                get_metadata: Some(provider_get_metadata::<P>),
                get_extension: Some(provider_get_extension),
            },
            indexer,
            plugin: PhantomData,
        }));
        // SAFETY: just allocated above, and nothing else refers to it yet.
        unsafe { (*provider).clap.provider_data = provider.cast() };
        provider.cast::<clap_preset_discovery_provider>()
    })
}

/// The provider behind a pointer the host got from `factory_create`.
///
/// # Safety
///
/// `provider` must be null or one `factory_create::<P>` returned and the host
/// has not destroyed, and the returned reference must not outlive it.
unsafe fn provider_of<'a, P: Plugin>(
    provider: *const clap_preset_discovery_provider,
) -> Option<&'a Provider<P>> {
    // SAFETY: per this function's contract `provider` is the first field of
    // a live `Provider<P>`, whose `provider_data` points to it.
    unsafe {
        provider
            .as_ref()?
            .provider_data
            .cast::<Provider<P>>()
            .as_ref()
    }
}

unsafe extern "C" fn provider_init<P: Plugin>(
    provider: *const clap_preset_discovery_provider,
) -> bool {
    guard(false, || {
        // SAFETY: the host passes a provider we created and has not
        // destroyed.
        let Some(provider) = (unsafe { provider_of::<P>(provider) }) else {
            return false;
        };
        // SAFETY: the host's indexer is valid until the provider is
        // destroyed.
        let Some(declare) =
            (unsafe { provider.indexer.as_ref() }).and_then(|indexer| indexer.declare_location)
        else {
            return false;
        };
        let location = clap_preset_discovery_location {
            flags: CLAP_PRESET_DISCOVERY_IS_FACTORY_CONTENT,
            name: LOCATION_NAME.as_ptr(),
            kind: CLAP_PRESET_DISCOVERY_LOCATION_PLUGIN,
            location: ptr::null(),
        };
        // SAFETY: the host's own function with its own indexer, and a
        // location whose strings outlive the call.
        unsafe { declare(provider.indexer, &raw const location) }
    })
}

unsafe extern "C" fn provider_destroy<P: Plugin>(provider: *const clap_preset_discovery_provider) {
    guard((), || {
        // The pointer is read out of `provider_data` as it was stored by
        // `factory_create`, not through a reference to the whole provider:
        // a pointer made from a shared reference may not be used to free.
        // SAFETY: the host passes a provider we created, once, and uses it
        // no more; the first field is valid to read.
        let Some(own) = (unsafe { provider.as_ref() })
            .map(|clap| clap.provider_data.cast::<Provider<P>>())
            .filter(|own| !own.is_null())
        else {
            return;
        };
        // SAFETY: `own` is the allocation `factory_create` made with
        // `Box::into_raw`, and nothing refers to it after `destroy`.
        drop(unsafe { Box::from_raw(own) });
    });
}

unsafe extern "C" fn provider_get_extension(
    _provider: *const clap_preset_discovery_provider,
    _extension_id: *const c_char,
) -> *const c_void {
    ptr::null()
}

/// The text of `text` as a C string, with any NUL removed.
fn c_text(text: &str) -> CString {
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

unsafe extern "C" fn provider_get_metadata<P: Plugin>(
    _provider: *const clap_preset_discovery_provider,
    location_kind: clap_preset_discovery_location_kind,
    location: *const c_char,
    receiver: *const clap_preset_discovery_metadata_receiver,
) -> bool {
    guard(false, || {
        // The only location is the plugin's own, which has no path.
        // SAFETY: the host passes a NUL-terminated string, or null.
        let named = unsafe { location.as_ref() }.is_some_and(|first| *first != 0);
        if location_kind != CLAP_PRESET_DISCOVERY_LOCATION_PLUGIN || named {
            return false;
        }
        // SAFETY: the host's receiver is valid for the call.
        let Some(receiver) = (unsafe { receiver.as_ref() }) else {
            return false;
        };
        let Some(begin) = receiver.begin_preset else {
            return false;
        };
        let id = descriptor::<P>().id;
        let plugin_id = clap_universal_plugin_id {
            abi: c"clap".as_ptr(),
            id,
        };
        for (index, preset) in P::PRESETS.iter().enumerate() {
            let name = c_text(preset.name);
            let key = c_text(&index.to_string());
            // SAFETY: the host's own functions with its own receiver, and
            // strings that live until the call returns.
            unsafe {
                if !begin(receiver, name.as_ptr(), key.as_ptr()) {
                    return false;
                }
                if let Some(add) = receiver.add_plugin_id {
                    add(receiver, &raw const plugin_id);
                }
                if let Some(set_flags) = receiver.set_flags {
                    set_flags(receiver, CLAP_PRESET_DISCOVERY_IS_FACTORY_CONTENT);
                }
            }
        }
        true
    })
}

// --- Loading ------------------------------------------------------------

/// The index a load key names: a decimal number, nothing else.
fn parse_key(key: &CStr) -> Option<usize> {
    let bytes = key.to_bytes();
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(bytes).ok()?.parse().ok()
}

unsafe extern "C" fn load_from_location<P: Plugin>(
    plugin: *const clap_plugin,
    location_kind: clap_preset_discovery_location_kind,
    location: *const c_char,
    load_key: *const c_char,
) -> bool {
    guard(false, || {
        // SAFETY: the host passes a plugin it created through our factory.
        let Some(instance) = (unsafe { instance::<P>(plugin) }) else {
            return false;
        };
        let host_presets = instance.host_preset_load.get().copied().flatten();
        let fail = |message: &str| {
            if let Some(on_error) = host_presets.and_then(|host| host.on_error) {
                let message = c_text(message);
                // SAFETY: the host's own function with its own pointer, on
                // the main thread, with the host's own strings back and a
                // message that lives until the call returns.
                unsafe {
                    on_error(
                        instance.host.as_ptr(),
                        location_kind,
                        location,
                        load_key,
                        0,
                        message.as_ptr(),
                    );
                }
            }
            false
        };
        if location_kind != CLAP_PRESET_DISCOVERY_LOCATION_PLUGIN {
            return fail("only the plugin's own presets can be loaded");
        }
        let key = if load_key.is_null() {
            None
        } else {
            // SAFETY: the host passes a NUL-terminated string, valid for the
            // call, and it is not null.
            Some(unsafe { CStr::from_ptr(load_key) })
        };
        let Some(index) = key.and_then(parse_key) else {
            return fail("the load key is not a preset number");
        };

        let flags = &instance.flags;
        {
            // While the values change, the audio side reports none of them.
            let _loading = flags.loading();
            if let Err(error) = apply_preset::<P>(&instance.params, index) {
                drop(_loading);
                return fail(&error.to_string());
            }
            // Every value may have changed without an event, so the host is
            // asked to read them all again, and the audio side does not
            // report them back as news. The plugin still hears each change
            // as a parameter event on the next block.
            flags.host_rereads(&*instance.params);
        }
        let mut rescan = CLAP_PARAM_RESCAN_VALUES;
        if flags.take_new_labels(&*instance.params) {
            rescan |= clap_sys::ext::params::CLAP_PARAM_RESCAN_INFO;
        }
        // SAFETY: `from_location` runs on the main thread, where the host's
        // parameter extension may be called, and the host outlives the
        // plugin.
        unsafe { rescan_params(instance.host.as_ptr(), rescan) };
        if let Some(loaded) = host_presets.and_then(|host| host.loaded) {
            // SAFETY: the host's own function with its own pointer, on the
            // main thread, with the strings the host gave.
            unsafe { loaded(instance.host.as_ptr(), location_kind, location, load_key) };
        }
        true
    })
}
