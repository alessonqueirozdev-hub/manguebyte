//! A plugin's latency and tail as they change while it runs.

use crate::{Plugin, Tail};

/// What a plugin's latency and tail were when a host last heard of them.
///
/// [`Plugin::latency_samples`] and [`Plugin::tail_samples`] may answer
/// something else after a block than they did before it: a convolution
/// whose new engine has another latency, a look-ahead whose time was
/// turned, a reverb whose decay was lengthened. A wrapper keeps one of
/// these on the audio thread, made when the plugin is activated, and asks
/// it after every block; each time something moved it says what, and the
/// wrapper tells its host in the way its format has (ADR 0033). Nothing
/// here allocates or locks.
///
/// ```
/// use manguebyte_plugin::{Tail, Timing};
///
/// let mut seen = Timing::new(64, Tail::Samples(1_000));
/// // Nothing moved: nothing to report.
/// assert_eq!(seen.update(64, Tail::Samples(1_000)), Default::default());
/// let changes = seen.update(128, Tail::Samples(1_000));
/// assert_eq!(changes.latency, Some(128));
/// assert_eq!(changes.tail, None);
/// // Told once; the same answer again is not news.
/// assert_eq!(seen.update(128, Tail::Samples(1_000)), Default::default());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    latency: usize,
    tail: Tail,
}

/// What moved since a [`Timing`] was last updated: the new value, or
/// `None` for one that did not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TimingChanges {
    /// The plugin's new latency in frames.
    pub latency: Option<usize>,
    /// The plugin's new tail.
    pub tail: Option<Tail>,
}

impl TimingChanges {
    /// Whether anything moved.
    pub const fn any(&self) -> bool {
        self.latency.is_some() || self.tail.is_some()
    }
}

impl Timing {
    /// Starts from what the host was told.
    pub const fn new(latency: usize, tail: Tail) -> Self {
        Self { latency, tail }
    }

    /// Starts from what `plugin` says now.
    pub fn of<P: Plugin>(plugin: &P) -> Self {
        Self::new(plugin.latency_samples(), plugin.tail_samples())
    }

    /// The latency the host was told last.
    pub const fn latency(&self) -> usize {
        self.latency
    }

    /// The tail the host was told last.
    pub const fn tail(&self) -> Tail {
        self.tail
    }

    /// Takes `latency` and `tail` as what the host is now told, and says
    /// which of them differ from what it was told before.
    pub fn update(&mut self, latency: usize, tail: Tail) -> TimingChanges {
        let changes = TimingChanges {
            latency: (latency != self.latency).then_some(latency),
            tail: (tail != self.tail).then_some(tail),
        };
        self.latency = latency;
        self.tail = tail;
        changes
    }

    /// Asks `plugin` and updates, as [`update`](Self::update) does.
    /// Real-time safe if the plugin's two methods are, as they must be.
    pub fn poll<P: Plugin>(&mut self, plugin: &P) -> TimingChanges {
        self.update(plugin.latency_samples(), plugin.tail_samples())
    }
}
