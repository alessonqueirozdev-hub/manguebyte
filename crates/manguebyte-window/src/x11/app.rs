//! An application's side of the X11 backend: its loop, its timers and its
//! clipboard.
//!
//! Each window of the application has a connection to the server to itself,
//! as a child window does, and the application has one more for the
//! clipboard. The loop waits on all their descriptors and on the nearest
//! timer, and handles one thing at a time: a window's turn, the
//! clipboard's requests, or one timer's tick. It starts no thread and keeps
//! nothing in a static.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::os::fd::BorrowedFd;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use manguebyte_plugin::editor::LoopToken;
use rustix::event::{PollFd, PollFlags};

use super::clipboard::Clipboard;
use super::refused;
use super::wait::wait;
use crate::window::{Inner, Platform, WindowError};

/// One timer of the loop.
struct Entry {
    token: LoopToken,
    period: Duration,
    due: Instant,
    /// Out while it runs.
    tick: Option<Box<dyn FnMut()>>,
}

/// The timers of an application: its own and its windows'.
#[derive(Default)]
pub(crate) struct Timers {
    next: Cell<u64>,
    entries: RefCell<Vec<Entry>>,
}

impl Timers {
    /// Calls `tick` every `period_ms` milliseconds while the loop runs.
    pub(super) fn every(&self, period_ms: u32, tick: Box<dyn FnMut()>) -> LoopToken {
        let token = LoopToken::new(self.next.get());
        self.next.set(token.get().wrapping_add(1));
        let period = Duration::from_millis(u64::from(period_ms.max(1)));
        self.entries.borrow_mut().push(Entry {
            token,
            period,
            due: Instant::now() + period,
            tick: Some(tick),
        });
        token
    }

    /// Stops the timer `token`.
    pub(super) fn cancel(&self, token: LoopToken) {
        let removed = {
            let mut entries = self.entries.borrow_mut();
            let index = entries.iter().position(|entry| entry.token == token);
            index.map(|index| entries.remove(index))
        };
        // What the call holds may reach the timers as it drops.
        drop(removed);
    }

    /// When the next tick is due.
    fn next_due(&self) -> Option<Instant> {
        self.entries.borrow().iter().map(|entry| entry.due).min()
    }

    /// The timers due at `now`, each of which is next due a period later:
    /// late ticks are not made up.
    fn due(&self, now: Instant) -> Vec<LoopToken> {
        self.entries
            .borrow_mut()
            .iter_mut()
            .filter(|entry| entry.due <= now)
            .map(|entry| {
                entry.due = now + entry.period;
                entry.token
            })
            .collect()
    }

    /// Runs the call of `token`, unless it was stopped meanwhile.
    fn run(&self, token: LoopToken) {
        let tick = self
            .entries
            .borrow_mut()
            .iter_mut()
            .find(|entry| entry.token == token)
            .and_then(|entry| entry.tick.take());
        let Some(mut tick) = tick else { return };
        tick();
        let mut entries = self.entries.borrow_mut();
        match entries.iter_mut().find(|entry| entry.token == token) {
            Some(entry) => entry.tick = Some(tick),
            // Stopped while it ran: it goes with nothing borrowed.
            None => {
                drop(entries);
                drop(tick);
            }
        }
    }
}

/// Something the loop found to do.
enum Ready {
    Window(Weak<Inner>),
    Clipboard,
    Timer(LoopToken),
}

/// The X11 side of an application.
pub(crate) struct X11App {
    pub(super) clipboard: Rc<Clipboard>,
    pub(super) timers: Rc<Timers>,
    /// What the last wait found, still to be done.
    ready: RefCell<VecDeque<Ready>>,
}

impl X11App {
    /// Connects to the server `DISPLAY` names.
    pub(crate) fn new() -> Result<X11App, WindowError> {
        Ok(X11App {
            clipboard: Rc::new(Clipboard::new()?),
            timers: Rc::default(),
            ready: RefCell::new(VecDeque::new()),
        })
    }

    /// Starts a timer of the application.
    pub(crate) fn every(&self, period_ms: u32, tick: impl FnMut() + 'static) -> LoopToken {
        self.timers.every(period_ms, Box::new(tick))
    }

    /// Stops a timer of the application.
    pub(crate) fn cancel(&self, token: LoopToken) {
        self.timers.cancel(token);
    }

    /// Does the next thing there is to do for `windows`, the application's,
    /// waiting for it if need be.
    pub(crate) fn step(&self, windows: &[Rc<Inner>]) -> Result<(), WindowError> {
        self.pump(windows, None, None)
    }

    /// The same, for a loop that also waits for something of its own, as a
    /// file dialog's does for the answer on the bus: the wait ends when
    /// `extra` says something or `until` has come, if sooner than the
    /// rest. The caller looks at what it waited for.
    pub(crate) fn pump(
        &self,
        windows: &[Rc<Inner>],
        extra: Option<BorrowedFd<'_>>,
        until: Option<Instant>,
    ) -> Result<(), WindowError> {
        if self.ready.borrow().is_empty() {
            self.wait(windows, extra, until)?;
        }
        let next = self.ready.borrow_mut().pop_front();
        match next {
            Some(Ready::Window(window)) => {
                if let Some(inner) = window.upgrade() {
                    if let Platform::X11(platform) = &inner.platform {
                        platform.turn(&inner, || {});
                    }
                }
            }
            Some(Ready::Clipboard) => self.clipboard.pump(),
            Some(Ready::Timer(token)) => self.timers.run(token),
            // The wait ended with nothing to do: the caller steps again.
            None => {}
        }
        Ok(())
    }

    /// Waits for a window's or the clipboard's connection to say something,
    /// or for a timer to be due, and notes what is ready.
    fn wait(
        &self,
        windows: &[Rc<Inner>],
        extra: Option<BorrowedFd<'_>>,
        until: Option<Instant>,
    ) -> Result<(), WindowError> {
        let mut watched = Vec::new();
        let mut descriptors = Vec::new();
        for inner in windows {
            let Platform::X11(platform) = &inner.platform else {
                continue;
            };
            if inner.is_open() {
                watched.push(Ready::Window(Rc::downgrade(inner)));
                descriptors.push(PollFd::new(platform.connection.stream(), PollFlags::IN));
            }
        }
        let clipboard = self.clipboard.descriptor();
        if let Some(descriptor) = &clipboard {
            watched.push(Ready::Clipboard);
            descriptors.push(PollFd::new(descriptor, PollFlags::IN));
        }
        let own = descriptors.len();
        if let Some(descriptor) = &extra {
            descriptors.push(PollFd::new(descriptor, PollFlags::IN));
        }
        let due = [self.timers.next_due(), until].into_iter().flatten().min();
        if descriptors.is_empty() && due.is_none() {
            // Nothing could ever end the wait.
            return Err(refused("waiting for the X server"));
        }
        let left = due.map(|due| due.saturating_duration_since(Instant::now()));
        if !wait(&mut descriptors, left) {
            return Err(refused("poll"));
        }
        let mut ready = self.ready.borrow_mut();
        for (what, descriptor) in watched.into_iter().zip(&descriptors[..own]) {
            // Anything said, a hang-up or an error included: the turn finds
            // out which.
            if !descriptor.revents().is_empty() {
                ready.push_back(what);
            }
        }
        ready.extend(
            self.timers
                .due(Instant::now())
                .into_iter()
                .map(Ready::Timer),
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timers_are_due_a_period_apart_and_stop_when_cancelled() {
        let timers = Rc::new(Timers::default());
        let ticks = Rc::new(Cell::new(0));
        let counted = Rc::clone(&ticks);
        let first = timers.every(10, Box::new(move || counted.set(counted.get() + 1)));
        let second = {
            let own = Rc::downgrade(&timers);
            let token = Rc::new(Cell::new(None));
            let mine = Rc::clone(&token);
            // It stops itself as it runs.
            let second = timers.every(
                0,
                Box::new(move || {
                    if let (Some(timers), Some(token)) = (own.upgrade(), mine.get()) {
                        timers.cancel(token);
                    }
                }),
            );
            token.set(Some(second));
            second
        };
        assert_ne!(first, second);
        let start = Instant::now();
        assert!(
            timers
                .next_due()
                .is_some_and(|due| due > start - Duration::from_secs(1))
        );
        // Long after both were due, each is due once.
        let late = start + Duration::from_secs(5);
        assert_eq!(timers.due(late), [first, second]);
        assert_eq!(timers.due(late), []);
        assert_eq!(timers.next_due(), Some(late + Duration::from_millis(1)));
        timers.run(first);
        timers.run(second);
        timers.run(second);
        assert_eq!(ticks.get(), 1);
        assert_eq!(timers.next_due(), Some(late + Duration::from_millis(10)));
        timers.cancel(first);
        timers.cancel(first);
        timers.run(first);
        assert_eq!((ticks.get(), timers.next_due()), (1, None));
    }
}
