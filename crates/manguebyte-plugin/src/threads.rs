//! The host's own threads, for a plugin that renders on several cores.
//!
//! A plugin that renders on a [`RenderPool`](manguebyte_core::pool::RenderPool)
//! brings its own worker threads. Some hosts offer theirs instead, since
//! they already run one thread per core and a plugin's own threads compete
//! with them: CLAP's `thread-pool` extension is the example. A
//! [`HostThreads`] is the plugin's side of that arrangement, made once with
//! the plugin and shared with whatever runs it (ADR 0036).
//!
//! The plugin returns it from [`Plugin::host_threads`](crate::Plugin::host_threads),
//! installs the helper of its pool with [`set_helper`](HostThreads::set_helper)
//! when it prepares, and in `process` asks the host to lend threads with
//! [`request`](HostThreads::request), which is what
//! [`RenderPool::run_with`](manguebyte_core::pool::RenderPool::run_with)
//! takes. The wrapper attaches the host to it, and calls
//! [`exec`](HostThreads::exec) on each thread the host lends. Without a
//! host that lends threads, `request` says no and the pool wakes its own
//! workers.
//!
//! ```
//! use std::sync::Arc;
//! use std::sync::atomic::{AtomicUsize, Ordering};
//! use manguebyte_plugin::HostThreads;
//!
//! let threads = HostThreads::new();
//! let helped = Arc::new(AtomicUsize::new(0));
//! let counter = Arc::clone(&helped);
//! threads.set_helper(move || {
//!     counter.fetch_add(1, Ordering::Relaxed);
//! });
//!
//! // No host has been attached: a request is turned down, and the pool
//! // would use its own workers.
//! assert!(!threads.request(3));
//!
//! // A host that runs each task at once, on this thread. It is handed the
//! // link when it is asked, so it need not keep a copy of it.
//! threads.attach(|tasks, link| {
//!     for _ in 0..tasks {
//!         link.exec();
//!     }
//!     true
//! });
//! assert!(threads.request(3));
//! assert_eq!(helped.load(Ordering::Relaxed), 3);
//! ```

use std::fmt;
use std::sync::{Arc, OnceLock, RwLock};

type Help = Arc<dyn Fn() + Send + Sync>;
type Request = Box<dyn Fn(usize, &HostThreads) -> bool + Send + Sync>;

struct Shared {
    /// What asks the host for threads, set once by the wrapper.
    request: OnceLock<Request>,
    /// What a thread the host lends does, set by the plugin when it
    /// prepares. A thread of the host never waits for it: see `exec`.
    help: RwLock<Option<Help>>,
}

/// The link between a plugin's render pool and the threads its host lends.
/// Cheap to clone; every copy is the same link.
#[derive(Clone)]
pub struct HostThreads {
    shared: Arc<Shared>,
}

impl HostThreads {
    /// A link with no host and no helper. Makes one allocation, so make it
    /// when the plugin is made, not in `process`.
    pub fn new() -> Self {
        Self {
            shared: Arc::new(Shared {
                request: OnceLock::new(),
                help: RwLock::new(None),
            }),
        }
    }

    /// Sets what a thread the host lends does: usually
    /// `move || helper.help()` with the [`Helper`](manguebyte_core::pool::Helper)
    /// of the plugin's pool. Replaces the one before. Call it from `prepare`,
    /// not while processing: it waits for a thread that is helping right
    /// now to finish.
    pub fn set_helper(&self, helper: impl Fn() + Send + Sync + 'static) {
        let helper: Help = Arc::new(helper);
        let mut slot = self
            .shared
            .help
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *slot = Some(helper);
    }

    /// Forgets the helper, so a thread the host lends does nothing. Call it
    /// when the pool it belongs to is dropped.
    pub fn clear_helper(&self) {
        let mut slot = self
            .shared
            .help
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *slot = None;
    }

    /// Connects the host: `request` is called with a number of tasks and
    /// this link, on the audio thread, and returns whether the host ran
    /// them all, each through [`exec`](Self::exec), before it returned. Only
    /// the first call counts, and a wrapper makes it; a plugin has no use
    /// for it. Returns whether this one was kept.
    ///
    /// The link is passed in rather than captured: a clone of it kept
    /// inside `request` would be stored in the link itself, and neither
    /// would ever be freed.
    pub fn attach(
        &self,
        request: impl Fn(usize, &HostThreads) -> bool + Send + Sync + 'static,
    ) -> bool {
        self.shared.request.set(Box::new(request)).is_ok()
    }

    /// Whether a host that lends threads has been attached.
    pub fn is_attached(&self) -> bool {
        self.shared.request.get().is_some()
    }

    /// Asks the host to run `tasks` helpers on its threads and waits until
    /// they are done. `false` if there is no such host or it refused, as it
    /// does outside `process`; then nothing ran. Call it on the audio
    /// thread, from inside `process` only, and not from the helper: the
    /// host does not allow a request inside a request. It does not allocate
    /// or lock. Has the shape [`RenderPool::run_with`](manguebyte_core::pool::RenderPool::run_with)
    /// takes.
    pub fn request(&self, tasks: usize) -> bool {
        self.shared
            .request
            .get()
            .is_some_and(|request| request(tasks, self))
    }

    /// Runs the helper once, on the calling thread. What a wrapper calls
    /// on each thread the host lends. Does nothing if there is no helper,
    /// or one is being replaced right now, so it never waits. Does not
    /// allocate or lock.
    pub fn exec(&self) {
        let slot = self.shared.help.try_read().ok();
        if let Some(help) = slot.as_deref().and_then(|help| help.as_ref()) {
            help();
        }
    }
}

impl Default for HostThreads {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for HostThreads {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostThreads")
            .field("attached", &self.is_attached())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn a_request_with_no_host_is_turned_down() {
        let threads = HostThreads::new();
        assert!(!threads.is_attached());
        assert!(!threads.request(2));
    }

    #[test]
    fn exec_without_a_helper_does_nothing() {
        HostThreads::new().exec();
    }

    #[test]
    fn only_the_first_host_is_kept() {
        let threads = HostThreads::new();
        assert!(threads.attach(|_, _| true));
        assert!(!threads.attach(|_, _| false));
        assert!(threads.request(1));
    }

    #[test]
    fn a_cleared_helper_is_not_run_and_a_new_one_replaces_the_old() {
        let threads = HostThreads::new();
        let count = Arc::new(AtomicUsize::new(0));
        let first = Arc::clone(&count);
        threads.set_helper(move || {
            first.fetch_add(1, Ordering::Relaxed);
        });
        threads.exec();
        let second = Arc::clone(&count);
        threads.set_helper(move || {
            second.fetch_add(10, Ordering::Relaxed);
        });
        threads.exec();
        threads.clear_helper();
        threads.exec();
        assert_eq!(count.load(Ordering::Relaxed), 11);
    }

    #[test]
    fn the_helper_may_run_on_many_threads_at_once() {
        let threads = HostThreads::new();
        let count = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&count);
        threads.set_helper(move || {
            counter.fetch_add(1, Ordering::Relaxed);
        });
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| threads.exec());
            }
        });
        assert_eq!(count.load(Ordering::Relaxed), 4);
    }
}
