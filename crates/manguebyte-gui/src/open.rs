//! An open editor: the window, the root, and the glue between them.

use std::cell::{Cell, RefCell};
use std::fmt;
use std::panic::{self, AssertUnwindSafe};
use std::rc::Rc;
use std::time::{Duration, Instant};

use manguebyte_gfx::{Color, Point};
use manguebyte_plugin::editor::{
    EditorContext, EditorError, HostSize, Key, KeyEvent, OpenEditor, ParentWindow, Resize,
    WindowApi, checked_scale,
};
use manguebyte_ui::{self as ui, MAX_BUFFER_SIDE, Root};
use manguebyte_window::{
    Event, Handled, IRect, PhysicalPoint, PhysicalSize, PointerEvent, TimerId, Window, WindowCx,
    WindowError, WindowHandler, WindowOptions,
};

use crate::editor::Editor;
use crate::zoom::{self, ZoomRules};

/// How often frames run while an editor is visible, in milliseconds:
/// about 60 a second. Win32 timers fire no faster than every 10 ms and
/// round to the system's tick.
pub const FRAME_PERIOD_MS: u32 = 16;

/// The window timer that runs frames.
pub(crate) const FRAME_TIMER: TimerId = TimerId(1);

/// Which window backend an editor opens with. An editor chooses it when it
/// opens (see `Editor::backend`), so that turning on the `headless`
/// feature only adds API.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Backend {
    /// The system's window inside the host's.
    Native,
    /// No system window at all; the test drives it.
    #[cfg_attr(not(any(test, feature = "headless")), allow(dead_code))]
    Headless,
}

impl Backend {
    /// Whether an editor can be put inside a parent of kind `api`.
    pub(crate) fn supports(self, api: WindowApi) -> bool {
        match self {
            Backend::Native => match api {
                WindowApi::Win32 => cfg!(windows),
                WindowApi::Cocoa => cfg!(target_os = "macos"),
                WindowApi::X11 => cfg!(target_os = "linux"),
                _ => false,
            },
            Backend::Headless => true,
        }
    }
}

/// The unit a host counts an editor's size in, which the kind of parent
/// decides (see [`HostSize`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unit {
    /// Device pixels, which grow with the scale: Win32 and X11.
    Pixels,
    /// Points, which the system scales by itself: Cocoa. The scale is the
    /// screen's, and the host never sets one.
    Points,
}

impl Unit {
    /// The unit of a parent of kind `api`.
    pub(crate) fn of(api: WindowApi) -> Unit {
        if api == WindowApi::Cocoa {
            Unit::Points
        } else {
            Unit::Pixels
        }
    }

    /// The scale that sizes in this unit are at, in a window at `scale`:
    /// the window's for pixels, 1 for points.
    fn scale(self, scale: f64) -> f64 {
        match self {
            Unit::Pixels => scale,
            Unit::Points => 1.0,
        }
    }

    /// The longest side, in this unit, of a window at `scale` that the
    /// interface can draw ([`MAX_BUFFER_SIDE`] device pixels).
    fn limit(self, scale: f64) -> u32 {
        match self {
            Unit::Pixels => MAX_BUFFER_SIDE,
            // `as` saturates; a scale is never below `MIN_SCALE`.
            Unit::Points => ((f64::from(MAX_BUFFER_SIDE) / scale).floor() as u32).max(1),
        }
    }

    /// The size, in this unit, of a window of `size` device pixels at
    /// `scale`.
    pub(crate) fn of_device(self, size: PhysicalSize, scale: f64) -> HostSize {
        match self {
            Unit::Pixels => host_size(size),
            Unit::Points => {
                let side = |length: u32| ((f64::from(length) / scale).round() as u32).max(1);
                HostSize::new(side(size.width), side(size.height))
            }
        }
    }

    /// The device pixels of a window of `size`, in this unit, at `scale`.
    /// Points are never more device pixels than the interface can draw.
    pub(crate) fn to_device(self, size: HostSize, scale: f64) -> PhysicalSize {
        match self {
            Unit::Pixels => physical(size),
            Unit::Points => {
                let side = |length: u32| {
                    // `as` saturates, which is what is wanted at the top.
                    ((f64::from(length) * scale).round() as u32).clamp(1, MAX_BUFFER_SIDE)
                };
                PhysicalSize::new(side(size.width), side(size.height))
            }
        }
    }
}

/// Makes sure the host gives `window` timers, which the frames run on.
///
/// An X11 window's timers are the host's. A host may watch the window's
/// connection and offer no timers; an editor there would answer input and
/// never show it, nor anything else that changes.
fn require_timers(window: &Window) -> Result<(), EditorError> {
    window
        .set_timer(FRAME_TIMER, FRAME_PERIOD_MS)
        .map_err(|_| {
            EditorError::Platform(
                "the editor draws on the host's timers, and the host gives none".into(),
            )
        })?;
    window.kill_timer(FRAME_TIMER);
    Ok(())
}

/// Where an editor's time comes from.
pub(crate) enum Clock {
    /// The system's clock, from when the editor opened.
    Real(Instant),
    /// A clock a test moves.
    #[cfg_attr(not(any(test, feature = "headless")), allow(dead_code))]
    Manual(Cell<Duration>),
}

impl Clock {
    pub(crate) fn now(&self) -> Duration {
        match self {
            Clock::Real(start) => start.elapsed(),
            Clock::Manual(now) => now.get(),
        }
    }
}

/// What the open editor and its window handler share.
pub(crate) struct Shared {
    /// The interface, until the editor closes or its window goes.
    pub(crate) root: RefCell<Option<Root>>,
    pub(crate) clock: Clock,
    context: EditorContext,
    /// The editor's size at scale 1.
    base: HostSize,
    rules: Resize,
    /// The scale the host gave, if it gave one.
    host_scale: Cell<Option<f64>>,
    /// The unit the host counts sizes in.
    unit: Cell<Unit>,
    /// The scale the window had at its last event, for working out sizes
    /// when the system's scale changes.
    scale_seen: Cell<f64>,
    /// Whether the host has been told the editor cannot go on.
    reported_closed: Cell<bool>,
    /// While set, a change of size or scale does not run a frame at once:
    /// the caller runs one when it has made all its changes.
    hold: Cell<bool>,
    /// Whether a frame was put off, because the editor was hidden or held.
    stale: Cell<bool>,
    /// Frames run, and frames that presented something.
    pub(crate) frames: Cell<u64>,
    pub(crate) presented: Cell<u64>,
    /// Over all frames: widgets that recorded a new scene, and layouts.
    pub(crate) painted: Cell<u64>,
    pub(crate) layouts: Cell<u64>,
    /// Whether the interface took typed text after the last input.
    typing: Cell<bool>,
    /// The keys and characters given to the interface since the last
    /// frame, with where they came from and what the interface said, so
    /// that the same keystroke arriving both ways is taken once.
    recent: RefCell<Vec<(Path, Typed, Handled)>>,
    /// Whether the window is an application's: the system sizes it for a
    /// new monitor itself, and it hears close requests.
    pub(crate) app: bool,
    /// What a close request does: closes the window unless this says no.
    pub(crate) close_request: RefCell<Option<CloseRequest>>,
    /// What the drag over the window carries, for the interface.
    dropping: RefCell<Option<ui::DropData>>,
    /// How the interface zooms to fit the window, if it does.
    zoom: Option<ZoomRules>,
    /// Whether the window was last below the size for no zoom at all.
    real_size: Cell<Option<bool>>,
    /// The window, the buffer's place in it and the colour of the bars, as
    /// last shown: when they change, all of it is shown again.
    letterbox: Cell<Option<Letterbox>>,
    /// Where the pointer last was in the window, while it is over it, for a
    /// zoomed interface that moves under it.
    pointer: Cell<Option<PhysicalPoint>>,
}

/// What the window shows around a zoomed interface's back buffer.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Letterbox {
    window: PhysicalSize,
    origin: PhysicalPoint,
    buffer: PhysicalSize,
    color: Color,
}

/// What an application decides on a close request: true to close.
pub(crate) type CloseRequest = Box<dyn FnMut(&WindowCx<'_>) -> bool>;

/// Which way a key reached the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Path {
    /// The editor's own window received it from the system.
    Window,
    /// The host delivered it through the plugin interface (VST 3's
    /// `onKeyDown` and `onKeyUp`).
    Host,
}

/// A keystroke, as compared between the two paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Typed {
    Key(KeyEvent),
    Text(char),
}

/// The most keystrokes remembered between two frames.
const RECENT: usize = 32;

/// The interface's clipboard: the system's, through the editor's window.
struct WindowClipboard(manguebyte_window::Clipboard);

impl ui::Clipboard for WindowClipboard {
    fn read_text(&self) -> Option<String> {
        self.0.read_text()
    }

    fn write_text(&self, text: &str) -> bool {
        self.0.write_text(text).is_ok()
    }
}

/// The character a key the host delivered types, if it types one: VST 3's
/// `onKeyDown` carries it, and no character message follows. Control (on
/// its own: Control with Alt is AltGr) and Command make shortcuts, not text.
fn typed_by(event: KeyEvent) -> Option<char> {
    let modifiers = event.modifiers;
    let shortcut = (modifiers.control && !modifiers.alt) || modifiers.meta;
    match event.key {
        Key::Character(c) if event.pressed && !shortcut && !c.is_control() => Some(c),
        _ => None,
    }
}

/// `size` with no side larger than the interface can draw
/// ([`MAX_BUFFER_SIDE`] device pixels).
pub(crate) fn cap(size: HostSize) -> HostSize {
    cap_to(size, MAX_BUFFER_SIDE)
}

/// `size` with no side longer than `limit`.
fn cap_to(size: HostSize, limit: u32) -> HostSize {
    HostSize::new(size.width.min(limit), size.height.min(limit))
}

/// `rules` with every limit capped (see [`cap`]), so that no size they give
/// is larger than the interface can draw. A shape that no size within the
/// capped limits can have is treated as free, as [`Resize::fit`] does.
fn capped(rules: Resize) -> Resize {
    capped_to(rules, MAX_BUFFER_SIDE)
}

/// `rules` with every limit's sides no longer than `limit`.
fn capped_to(rules: Resize, limit: u32) -> Resize {
    let cap = |size| cap_to(size, limit);
    match rules {
        Resize::Fixed => Resize::Fixed,
        Resize::Free { min, max } => Resize::Free {
            min: cap(min),
            max: cap(max),
        },
        Resize::Ratio {
            min,
            max,
            width,
            height,
        } => Resize::Ratio {
            min: cap(min),
            max: cap(max),
            width,
            height,
        },
    }
}

/// The size in the host's unit that the editor wants at `scale`, given
/// that it is `current` at `old` now: its size at scale 1 scaled for a
/// fixed editor, and otherwise the same logical size, within the rules;
/// never larger than the interface can draw.
fn size_at(base: HostSize, rules: Resize, current: HostSize, old: f64, scale: f64) -> HostSize {
    if !rules.can_resize() {
        return cap(base.scale_by(scale));
    }
    let side = |length: u32| -> u32 {
        let device = (f64::from(length) / old * scale).round();
        // `as` saturates, which is what is wanted at the top.
        (device as u32).max(1)
    };
    let wanted = HostSize::new(side(current.width), side(current.height));
    capped(rules.scaled(scale)).fit(wanted, wanted)
}

fn host_size(size: PhysicalSize) -> HostSize {
    HostSize::new(size.width, size.height)
}

fn physical(size: HostSize) -> PhysicalSize {
    PhysicalSize::new(size.width, size.height)
}

pub(crate) fn editor_error(error: WindowError) -> EditorError {
    match error {
        WindowError::Unsupported(api) => EditorError::Unsupported(api),
        WindowError::NoHostLoop => EditorError::NoHostLoop,
        other => EditorError::Platform(other.to_string()),
    }
}

impl Shared {
    /// What an editor of `base` size within `rules` shares with its window,
    /// before either is made: nothing drawn until it is let go (`hold`).
    pub(crate) fn new(
        context: EditorContext,
        base: HostSize,
        rules: Resize,
        scale: Option<f64>,
        clock: Clock,
        app: bool,
        zoom: Option<ZoomRules>,
    ) -> Rc<Shared> {
        Rc::new(Shared {
            root: RefCell::new(None),
            clock,
            context,
            base,
            rules,
            host_scale: Cell::new(scale),
            unit: Cell::new(Unit::Pixels),
            scale_seen: Cell::new(scale.unwrap_or(1.0)),
            reported_closed: Cell::new(false),
            hold: Cell::new(true),
            stale: Cell::new(false),
            frames: Cell::new(0),
            presented: Cell::new(0),
            painted: Cell::new(0),
            layouts: Cell::new(0),
            typing: Cell::new(false),
            recent: RefCell::new(Vec::with_capacity(RECENT)),
            app,
            close_request: RefCell::new(None),
            dropping: RefCell::new(None),
            zoom,
            real_size: Cell::new(None),
            letterbox: Cell::new(None),
            pointer: Cell::new(None),
        })
    }

    /// Lets the frames go, after the window and the root are made.
    pub(crate) fn release(&self) {
        self.hold.set(false);
    }

    /// The person asked to close the application window: it closes unless
    /// the application's answer says no.
    fn close_requested(&self, window: &WindowCx<'_>) {
        let decide = self.close_request.borrow_mut().take();
        let close = match decide {
            Some(mut decide) => {
                let close = decide(window);
                let mut slot = self.close_request.borrow_mut();
                if slot.is_none() {
                    *slot = Some(decide);
                }
                close
            }
            None => true,
        };
        if close {
            window.close();
        }
    }

    /// Gives a drag from another program to the interface.
    fn file_drop(&self, window: &WindowCx<'_>, event: Event) -> Handled {
        let at = |pointer: PointerEvent| self.pointer_at(pointer);
        let drop = match event {
            Event::DragEnter(pointer) => {
                *self.dropping.borrow_mut() = window.drag_data().map(|data| {
                    let dropped = ui::DropData::files(data.files.iter().cloned());
                    match &data.text {
                        Some(text) => dropped.with_text(text.clone()),
                        None => dropped,
                    }
                });
                ui::FileDrop::Enter { at: at(pointer) }
            }
            Event::DragOver(pointer) => ui::FileDrop::Over { at: at(pointer) },
            Event::Drop(pointer) => ui::FileDrop::Drop { at: at(pointer) },
            _ => ui::FileDrop::Leave,
        };
        let data = self.dropping.borrow().clone().unwrap_or_default();
        if matches!(drop, ui::FileDrop::Leave | ui::FileDrop::Drop { .. }) {
            *self.dropping.borrow_mut() = None;
        }
        let handled = self.guarded(window, || {
            let Ok(mut slot) = self.root.try_borrow_mut() else {
                return Handled::No;
            };
            match slot.as_mut().map(|root| root.file_drop(drop, &data)) {
                Some(ui::Handled::Yes) => Handled::Yes,
                _ => Handled::No,
            }
        });
        handled.unwrap_or(Handled::No)
    }

    /// Brings the root to the window's size and scale: with zoom to fit,
    /// the layout's own size and the scale that fits it in the window,
    /// with the buffer in the middle.
    fn sync(&self, root: &mut Root, window: &WindowCx<'_>) {
        let (size, scale) = match self.zoom {
            Some(rules) => {
                let mut real = self.real_size.get();
                let fitted = zoom::fit(self.base, rules, window.size(), window.scale(), &mut real);
                self.real_size.set(real);
                (fitted.size, fitted.scale)
            }
            None => (window.logical_size(), window.scale() as f32),
        };
        let before = (root.scale(), root.origin());
        if root.size() != size || root.scale() != scale {
            root.resize(size, scale);
        }
        if self.zoom.is_some() {
            let origin = zoom::origin(window.size(), root.pixels());
            root.set_origin(origin.x, origin.y);
            // The same pixel of the window is somewhere else in the interface.
            if (root.scale(), root.origin()) != before {
                if let Some(at) = self.pointer.get() {
                    let at = in_interface(root, at);
                    root.set_pointer(Some(at));
                }
            }
        }
    }

    /// Keeps where the pointer is, for a zoomed interface.
    fn follow_pointer(&self, event: Event) {
        if self.zoom.is_none() {
            return;
        }
        match event {
            Event::PointerDown { pointer, .. }
            | Event::PointerUp { pointer, .. }
            | Event::Wheel { pointer, .. }
            | Event::PointerMove(pointer) => self.pointer.set(Some(pointer.physical)),
            Event::PointerLeave => self.pointer.set(None),
            _ => {}
        }
    }

    /// Where `pointer` is in the interface's logical pixels: the window
    /// worked it out at the window's scale, which is the interface's unless
    /// it zooms.
    fn pointer_at(&self, pointer: PointerEvent) -> Point {
        if self.zoom.is_none() {
            return pointer.position;
        }
        self.read_root(|root| in_interface(root, pointer.physical))
            .unwrap_or(pointer.position)
    }

    /// Whether `pointer` is on the bars around a zoomed interface, where
    /// nothing of the interface hears it. While a menu is open it does:
    /// a press outside a menu closes it, wherever that is.
    fn on_bars(&self, pointer: PointerEvent) -> bool {
        self.zoom.is_some()
            && self
                .read_root(|root| {
                    if root.has_menu() {
                        return false;
                    }
                    let (x, y) = root.origin();
                    let pixels = root.pixels();
                    let across = |at: i32, from: i32, length: u32| {
                        let at = i64::from(at) - i64::from(from);
                        at < 0 || at >= i64::from(length)
                    };
                    across(pointer.physical.x, x, pixels.width())
                        || across(pointer.physical.y, y, pixels.height())
                })
                .unwrap_or(false)
    }

    /// Whether the interface is gone: the editor gave up on it.
    fn is_closed(&self) -> bool {
        self.root.try_borrow().is_ok_and(|root| root.is_none())
    }

    /// Runs `work`, which uses the interface. If it panics, the interface
    /// is dropped and the host is told at once (see [`give_up`]), so that
    /// no gesture stays open and the host does not wait for its next call
    /// to the editor to find out; the frame timer stops. Returns `None`
    /// then.
    ///
    /// [`give_up`]: Self::give_up
    fn guarded<T>(&self, window: &WindowCx<'_>, work: impl FnOnce() -> T) -> Option<T> {
        match panic::catch_unwind(AssertUnwindSafe(work)) {
            Ok(value) => Some(value),
            Err(payload) => {
                // A payload whose drop panics too is not let out.
                let _ = panic::catch_unwind(AssertUnwindSafe(move || drop(payload)));
                window.kill_timer(FRAME_TIMER);
                self.give_up();
                None
            }
        }
    }

    /// Runs one frame and presents what it drew again. Returns whether it
    /// presented anything.
    pub(crate) fn frame(&self, window: &WindowCx<'_>) -> bool {
        self.stale.set(false);
        // A keystroke that has not come the other way by now is not going
        // to.
        self.recent.borrow_mut().clear();
        let presented = self
            .guarded(window, || self.frame_unguarded(window))
            .unwrap_or(false);
        // The caret is where the frame drew it.
        let caret = self.read_root(caret_in_device).flatten();
        window.set_text_caret(caret);
        presented
    }

    fn frame_unguarded(&self, window: &WindowCx<'_>) -> bool {
        let Ok(mut slot) = self.root.try_borrow_mut() else {
            return false;
        };
        let Some(root) = slot.as_mut() else {
            return false;
        };
        self.sync(root, window);
        let frame = root.frame(self.clock.now());
        self.frames.set(self.frames.get().wrapping_add(1));
        self.painted
            .set(self.painted.get().wrapping_add(frame.painted as u64));
        if frame.laid_out {
            self.layouts.set(self.layouts.get().wrapping_add(1));
        }
        let presented = if self.zoom.is_some() {
            self.present_zoomed(root, window)
        } else if frame.damage.is_empty() {
            return false;
        } else {
            // Fails only once the window is gone, when there is nothing to
            // show anything on.
            window.present(frame.pixels, frame.damage).is_ok()
        };
        if presented {
            self.presented.set(self.presented.get().wrapping_add(1));
        }
        presented
    }

    /// Shows what a zoomed interface's last frame drew, where it goes in the
    /// window, and the bars when they have changed: a window that grew on
    /// the axis with room to spare changes nothing in the interface, and
    /// still has to be drawn. Returns whether it showed anything.
    fn present_zoomed(&self, root: &Root, window: &WindowCx<'_>) -> bool {
        let pixels = root.pixels();
        let (x, y) = root.origin();
        let origin = PhysicalPoint::new(x, y);
        let now = Letterbox {
            window: window.size(),
            origin,
            buffer: PhysicalSize::new(pixels.width(), pixels.height()),
            color: root.theme().palette.background,
        };
        if self.letterbox.get() != Some(now) {
            self.letterbox.set(Some(now));
            let shown = window
                .present_at(pixels, &[pixels.bounds()], origin)
                .is_ok();
            // One at a time: rectangles shown together may be merged, and
            // what joins two bars is the interface.
            for bar in zoom::bars(now.window, pixels, origin) {
                let _ = window.present_color(now.color, &[bar]);
            }
            return shown;
        }
        let damage = root.last_damage();
        !damage.is_empty() && window.present_at(pixels, damage, origin).is_ok()
    }

    /// `read` of the interface, if there is one and it is not busy.
    fn read_root<T>(&self, read: impl FnOnce(&Root) -> T) -> Option<T> {
        let slot = self.root.try_borrow().ok()?;
        slot.as_ref().map(read)
    }

    /// Tells the window what the interface now wants of the keyboard: every
    /// key while it takes typed text or a menu is open, so that a host's
    /// dialog keeps none of Tab, Enter and Escape; the keyboard itself when
    /// either starts and the window does not have it, so that the keys that
    /// follow come to the window rather than through the host; and where
    /// the caret is.
    fn follow_typing(&self, window: &WindowCx<'_>) {
        let Some((wants, caret)) =
            self.read_root(|root| (root.wants_text() || root.has_menu(), caret_in_device(root)))
        else {
            return;
        };
        window.set_wants_all_keys(wants);
        let started = wants && !self.typing.get();
        self.typing.set(wants);
        if started {
            window.take_focus();
        }
        window.set_text_caret(caret);
    }

    /// Gives a keystroke that came by `path` to the interface, unless the
    /// same one came the other way since the last frame: then it was taken
    /// already, and the answer it got then is given again.
    fn deliver_typed(&self, window: &WindowCx<'_>, path: Path, typed: Typed) -> Handled {
        let earlier = {
            let mut recent = self.recent.borrow_mut();
            let found = recent
                .iter()
                .position(|&(from, seen, _)| from != path && seen == typed);
            found.map(|at| recent.remove(at).2)
        };
        if let Some(handled) = earlier {
            return handled;
        }
        let event = match typed {
            Typed::Key(key) => ui::Event::Key(key),
            Typed::Text(c) => ui::Event::Text(c),
        };
        let handled = self.deliver(window, event);
        let mut recent = self.recent.borrow_mut();
        if recent.len() >= RECENT {
            recent.remove(0);
        }
        recent.push((path, typed, handled));
        handled
    }

    /// The window's size or scale changed: a frame now, unless the editor
    /// is hidden, which does no work, or a caller holds frames back. Then
    /// the frame is put off until the editor is shown or let go.
    fn refresh(&self, window: &WindowCx<'_>) {
        if self.hold.get() || !window.is_visible() {
            self.stale.set(true);
        } else {
            self.frame(window);
        }
    }

    /// Shows `rects` of the root's back buffer, as the system asked.
    fn repaint(&self, window: &WindowCx<'_>, rects: &[IRect]) {
        let Ok(slot) = self.root.try_borrow() else {
            return;
        };
        let Some(root) = slot.as_ref() else {
            return;
        };
        if self.zoom.is_none() {
            let _ = window.present(root.pixels(), rects);
            return;
        }
        // `rects` are the window's; what is shown counts from the buffer's
        // corner.
        let pixels = root.pixels();
        let (x, y) = root.origin();
        let origin = PhysicalPoint::new(x, y);
        let inside: Vec<IRect> = rects
            .iter()
            .map(|rect| {
                IRect::new(
                    rect.x.saturating_sub(x),
                    rect.y.saturating_sub(y),
                    rect.width,
                    rect.height,
                )
            })
            .collect();
        let _ = window.present_at(pixels, &inside, origin);
        let color = root.theme().palette.background;
        for bar in zoom::bars(window.size(), pixels, origin) {
            if rects.iter().any(|rect| rect.intersect(&bar).is_some()) {
                let _ = window.present_color(color, &[bar]);
            }
        }
    }

    /// Gives `event` to the root. Not used if there is no root, or if it is
    /// busy (it never is: the window does not re-enter its handler, and
    /// wrappers never call an editor that is calling out).
    pub(crate) fn deliver(&self, window: &WindowCx<'_>, event: ui::Event) -> Handled {
        let handled = self.guarded(window, || {
            let Ok(mut slot) = self.root.try_borrow_mut() else {
                return Handled::No;
            };
            match slot.as_mut().map(|root| root.event(event)) {
                Some(ui::Handled::Yes) => Handled::Yes,
                _ => Handled::No,
            }
        });
        // A move neither starts nor ends typing or a menu, and comes often:
        // asking the interface costs a description of the focused widget.
        if !matches!(event, ui::Event::PointerMove { .. }) {
            self.follow_typing(window);
        }
        handled.unwrap_or(Handled::No)
    }

    /// The window is gone or the interface failed: the interface is
    /// dropped, which ends its gestures, and the host is told once.
    fn give_up(&self) {
        let root = self
            .root
            .try_borrow_mut()
            .ok()
            .and_then(|mut slot| slot.take());
        // A widget that panics as it is dropped does not stop the host
        // from being told; the wrapper's link ends what it leaves open.
        let _ = panic::catch_unwind(AssertUnwindSafe(move || drop(root)));
        if !self.reported_closed.replace(true) {
            self.context.closed();
        }
    }

    /// The system's scale changed and the host gave none: the editor asks
    /// for its size at the new scale.
    fn follow_system_scale(&self, window: &WindowCx<'_>, old: f64, scale: f64) {
        // An application's window takes the size the system suggests for
        // its new monitor by itself, and a view keeps its size in points,
        // which is the host's.
        if self.app
            || self.unit.get() == Unit::Points
            || self.host_scale.get().is_some()
            || self.is_closed()
        {
            return;
        }
        let current = host_size(window.size());
        let wanted = size_at(self.base, self.rules, current, old, scale);
        if wanted == current {
            return;
        }
        if let Some(granted) = self.context.request_resize(wanted) {
            let _ = window.resize(physical(cap(granted)));
        }
    }
}

/// Where the caret of what is being typed into is, in the window's device
/// pixels.
fn caret_in_device(root: &Root) -> Option<IRect> {
    let caret = root.caret()?.to_device(root.scale());
    let (x, y) = root.origin();
    Some(IRect::new(
        caret.x.saturating_add(x),
        caret.y.saturating_add(y),
        caret.width,
        caret.height,
    ))
    .filter(|rect| !rect.is_empty())
}

/// A pixel of the window, in the logical pixels of a zoomed interface.
fn in_interface(root: &Root, at: PhysicalPoint) -> Point {
    let (x, y) = root.origin();
    let scale = f64::from(root.scale());
    let along = |at: i32, from: i32| ((f64::from(at) - f64::from(from)) / scale) as f32;
    Point::new(along(at.x, x), along(at.y, y))
}

/// What the window calls with every event.
pub(crate) struct Glue {
    shared: Rc<Shared>,
}

impl Glue {
    pub(crate) fn new(shared: &Rc<Shared>) -> Glue {
        Glue {
            shared: Rc::clone(shared),
        }
    }
}

/// A window event as the interface receives it, if it has a meaning there,
/// with pointers placed in the interface by `at`.
fn to_ui(event: Event, at: impl Fn(PointerEvent) -> Point) -> Option<ui::Event> {
    let button = |button: manguebyte_window::Button| match button {
        manguebyte_window::Button::Secondary => ui::Button::Secondary,
        manguebyte_window::Button::Middle => ui::Button::Middle,
        _ => ui::Button::Primary,
    };
    Some(match event {
        Event::PointerDown {
            pointer,
            button: pressed,
            clicks,
        } => ui::Event::PointerDown {
            at: at(pointer),
            button: button(pressed),
            clicks,
            modifiers: pointer.modifiers,
        },
        Event::PointerMove(pointer) => ui::Event::PointerMove {
            at: at(pointer),
            modifiers: pointer.modifiers,
        },
        Event::PointerUp {
            pointer,
            button: released,
        } => ui::Event::PointerUp {
            at: at(pointer),
            button: button(released),
            modifiers: pointer.modifiers,
        },
        Event::PointerCancel => ui::Event::PointerCancel,
        Event::PointerLeave => ui::Event::PointerLeave,
        Event::Wheel { pointer, delta } => ui::Event::Wheel {
            at: at(pointer),
            delta,
            modifiers: pointer.modifiers,
        },
        Event::Key { key, .. } => ui::Event::Key(key),
        Event::Text(c) => ui::Event::Text(c),
        Event::Focus(gained) => ui::Event::Focus(gained),
        // Everything else means nothing to the interface.
        _ => return None,
    })
}

impl WindowHandler for Glue {
    fn event(&mut self, window: &WindowCx<'_>, event: Event) -> Handled {
        let shared = &self.shared;
        shared.follow_pointer(event);
        match event {
            Event::Paint(damage) => {
                // Brought up to date first, so that what is shown is what
                // the interface is now; then what the system asked for.
                shared.frame(window);
                shared.repaint(window, damage.rects());
                Handled::Yes
            }
            Event::Timer(FRAME_TIMER) => {
                shared.frame(window);
                Handled::Yes
            }
            Event::Resized(_) => {
                shared.refresh(window);
                Handled::Yes
            }
            Event::ScaleChanged(scale) => {
                let old = shared.scale_seen.replace(scale);
                shared.follow_system_scale(window, old, scale);
                // The system gives an application's window its size for the
                // new monitor straight after the scale. A frame between them
                // would lay out the old size at the new scale, half or twice
                // the room, and a layout chosen by room would change for it,
                // and lose its focus and gestures. That size's frame shows
                // it; with no new size, the next frame the timer runs.
                if !shared.app {
                    shared.refresh(window);
                }
                Handled::Yes
            }
            Event::Closed => {
                shared.give_up();
                Handled::Yes
            }
            Event::CloseRequested => {
                shared.close_requested(window);
                Handled::Yes
            }
            Event::DragEnter(_) | Event::DragOver(_) | Event::DragLeave | Event::Drop(_) => {
                shared.file_drop(window, event)
            }
            Event::Key { key, .. } => shared.deliver_typed(window, Path::Window, Typed::Key(key)),
            Event::Text(c) => shared.deliver_typed(window, Path::Window, Typed::Text(c)),
            // The bars around a zoomed interface are not part of it: a
            // press there leaves the focus where it is, and the wheel does
            // nothing.
            Event::PointerDown { pointer, .. } | Event::Wheel { pointer, .. }
                if shared.on_bars(pointer) =>
            {
                Handled::No
            }
            other => match to_ui(other, |pointer| shared.pointer_at(pointer)) {
                Some(event) => shared.deliver(window, event),
                None => Handled::No,
            },
        }
    }
}

/// An editor inside the host's window.
pub(crate) struct Opened {
    pub(crate) shared: Rc<Shared>,
    pub(crate) window: Window,
}

impl Opened {
    /// The rules in the host's unit at the scale in use, capped at what
    /// the interface can draw.
    fn rules(&self) -> Resize {
        let unit = self.shared.unit.get();
        let scale = self.window.scale();
        capped_to(
            self.shared.rules.scaled(unit.scale(scale)),
            unit.limit(scale),
        )
    }

    /// Tells the host, once, if the window's handler failed outside the
    /// glue's own guard (the glue catches a failing interface itself).
    fn check(&self) {
        if self.window.is_poisoned() {
            self.shared.give_up();
        }
    }

    /// Runs the frame that was put off while frames were held or the
    /// editor hidden, if there is one and the editor is visible.
    fn catch_up(&self) {
        if self.shared.stale.get() && self.window.is_visible() {
            self.shared.frame(&self.window.cx());
        }
    }
}

impl OpenEditor for Opened {
    fn size(&self) -> HostSize {
        self.shared
            .unit
            .get()
            .of_device(self.window.size(), self.window.scale())
    }

    fn fit(&self, wanted: HostSize) -> HostSize {
        self.rules().fit(self.size(), wanted)
    }

    fn set_size(&mut self, size: HostSize) -> bool {
        self.check();
        let current = self.size();
        if size == current {
            return true;
        }
        if self.rules().fit(current, size) != size {
            return false;
        }
        let device = self.shared.unit.get().to_device(size, self.window.scale());
        self.window.resize(device).is_ok() && self.size() == size
    }

    fn set_scale(&mut self, scale: f64) -> bool {
        self.check();
        let Some(scale) = checked_scale(scale) else {
            return false;
        };
        let shared = &self.shared;
        // Points are scaled by the system, and only by the system.
        if shared.unit.get() == Unit::Points {
            return false;
        }
        let current = self.size();
        let wanted = size_at(
            shared.base,
            shared.rules,
            current,
            self.window.scale(),
            scale,
        );
        // The new scale and the size the host grants for it are drawn once,
        // together, at the end: no frame at the old size and the new scale.
        shared.hold.set(true);
        let before = shared.host_scale.replace(Some(scale));
        let taken = self.window.set_host_scale(Some(scale)).is_ok();
        if !taken {
            shared.host_scale.set(before);
        } else if wanted != current && !shared.is_closed() {
            // An editor that gave up asks the host for nothing.
            if let Some(granted) = shared.context.request_resize(wanted) {
                let _ = self.window.resize(physical(cap(granted)));
            }
        }
        shared.hold.set(false);
        self.catch_up();
        taken
    }

    fn set_visible(&mut self, visible: bool) {
        self.check();
        if self.window.set_visible(visible).is_err() {
            return;
        }
        if !visible {
            // A hidden editor does no work.
            self.window.kill_timer(FRAME_TIMER);
        } else if !self.shared.is_closed() {
            let _ = self.window.set_timer(FRAME_TIMER, FRAME_PERIOD_MS);
            // What changed while it was hidden is shown at once.
            self.catch_up();
        }
    }

    /// A key the host delivered through the plugin interface, as VST 3
    /// hosts may (`onKeyDown`, `onKeyUp`). It goes to the interface as a
    /// key; and while the interface takes typed text, the character it
    /// types follows as typed text, since no character message follows a
    /// key that came this way. A key that also reaches the editor's own
    /// window before the next frame, as some hosts send both, is taken
    /// once.
    fn key(&mut self, event: KeyEvent) -> bool {
        self.check();
        let window = self.window.cx();
        let shared = &self.shared;
        let mut used = shared.deliver_typed(&window, Path::Host, Typed::Key(event)) == Handled::Yes;
        let wants = shared.read_root(Root::wants_text).unwrap_or(false);
        if let Some(c) = typed_by(event).filter(|_| wants) {
            used |= shared.deliver_typed(&window, Path::Host, Typed::Text(c)) == Handled::Yes;
        }
        used
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        self.window.kill_timer(FRAME_TIMER);
        // The interface first, while the window and the host are still
        // there: it ends any gesture a control holds.
        let root = self
            .shared
            .root
            .try_borrow_mut()
            .ok()
            .and_then(|mut slot| slot.take());
        drop(root);
        // The window goes with the fields, and its handler with it.
    }
}

impl fmt::Debug for Opened {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Opened")
            .field("window", &self.window)
            .finish_non_exhaustive()
    }
}

/// Builds the interface of `view` for `window`, on `context`, in `theme`,
/// copying to and pasting from the system's clipboard through the window.
pub(crate) fn attach_root(
    shared: &Shared,
    window: &Window,
    view: ui::View,
    theme: ui::Theme,
    context: EditorContext,
) {
    let mut root = Root::new(view, window.logical_size(), window.scale() as f32, context)
        .with_theme(theme)
        .with_clipboard(Rc::new(WindowClipboard(window.clipboard())));
    // In the place it will have, for what comes before the first frame.
    shared.sync(&mut root, &window.cx());
    // People who asked the system for less motion get none: transitions
    // jump. A headless window, on a test's clock, keeps the theme's, so
    // that what it draws does not depend on the machine.
    if matches!(shared.clock, Clock::Real(_)) {
        root.set_system_motion(manguebyte_window::system_motion());
    }
    *shared.root.borrow_mut() = Some(root);
}

/// Opens `spec` inside `parent` with `backend`.
pub(crate) fn open_with(
    spec: &Editor,
    backend: Backend,
    parent: ParentWindow,
    scale: Option<f64>,
    context: EditorContext,
) -> Result<Box<dyn OpenEditor>, EditorError> {
    open_window(spec, backend, parent, scale, context).map(|opened| Box::new(opened) as _)
}

/// Opens `spec` inside `parent` with `backend`, as [`open_with`] does, and
/// returns the editor as it is.
pub(crate) fn open_window(
    spec: &Editor,
    backend: Backend,
    parent: ParentWindow,
    scale: Option<f64>,
    context: EditorContext,
) -> Result<Opened, EditorError> {
    if !backend.supports(parent.api()) {
        return Err(EditorError::Unsupported(parent.api()));
    }
    // Wrappers give only scales `checked_scale` accepts; anything else is
    // taken as no scale at all.
    let scale = scale.and_then(checked_scale);
    let size = cap(spec.size.scale_by(scale.unwrap_or(1.0)));
    let clock = match backend {
        Backend::Native => Clock::Real(Instant::now()),
        Backend::Headless => Clock::Manual(Cell::new(Duration::ZERO)),
    };
    // Until it opens, nothing is drawn: the first frame timer tick draws
    // everything.
    let shared = Shared::new(
        context.clone(),
        spec.size,
        spec.resize,
        scale,
        clock,
        false,
        spec.zoom_rules(),
    );
    let unit = Unit::of(parent.api());
    shared.unit.set(unit);
    // Hidden, and with no frame timer, until the host shows it: CLAP's
    // `show`, or the VST 3 wrapper once `attached` succeeded. Both reach the
    // editor as `set_visible(true)`, which starts the timer.
    let mut options = WindowOptions::new(physical(size)).hidden();
    if let Some(scale) = scale {
        options = options.with_scale(scale);
    }
    if spec.accepts_drops {
        options = options.with_file_drops();
    }
    let glue = Glue::new(&shared);
    #[cfg_attr(not(feature = "headless"), allow(unused_variables))]
    let (window, headless) = match backend {
        Backend::Native => {
            // The context is how an X11 window reaches the host's loop.
            let window =
                Window::open_with_context(parent, options, &context, glue).map_err(editor_error)?;
            if parent.api() == WindowApi::X11 {
                require_timers(&window)?;
            }
            (window, None)
        }
        Backend::Headless => {
            let (window, headless) = Window::headless(options, glue).map_err(editor_error)?;
            (window, Some(headless))
        }
    };
    attach_root(&shared, &window, (spec.view)(), spec.theme, context);

    // An editor given no scale uses the system's, and asks for its size at
    // that scale. A view counts in points, which the system scales: it
    // opened at its size in device pixels, and takes as many more as a
    // point has, with nothing to ask the host.
    let system = window.scale();
    shared.scale_seen.set(system);
    if unit == Unit::Points {
        let wanted = unit.to_device(cap_to(size, unit.limit(system)), system);
        if wanted != window.size() {
            let _ = window.resize(wanted);
        }
    } else if scale.is_none() && system != 1.0 {
        let current = host_size(window.size());
        let wanted = size_at(spec.size, spec.resize, current, 1.0, system);
        if wanted != current {
            if let Some(granted) = shared.context.request_resize(wanted) {
                let _ = window.resize(physical(cap(granted)));
            }
        }
    }
    shared.hold.set(false);
    let opened = Opened { shared, window };
    #[cfg(feature = "headless")]
    if let (Some(headless), Some(hook)) = (headless, &spec.on_headless) {
        hook(crate::HeadlessEditor::new(
            headless,
            Rc::downgrade(&opened.shared),
        ));
    }
    Ok(opened)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fixed_editor_scales_its_own_size() {
        let base = HostSize::new(300, 200);
        assert_eq!(
            size_at(base, Resize::Fixed, HostSize::new(7, 7), 1.0, 1.5),
            HostSize::new(450, 300)
        );
    }

    #[test]
    fn a_resizable_editor_keeps_its_logical_size_within_its_rules() {
        let base = HostSize::new(300, 200);
        let rules = Resize::Free {
            min: HostSize::new(200, 100),
            max: HostSize::new(600, 400),
        };
        // 400 by 300 at 1 is 800 by 600 at 2, and the maximum at 2 is
        // 1200 by 800.
        assert_eq!(
            size_at(base, rules, HostSize::new(400, 300), 1.0, 2.0),
            HostSize::new(800, 600)
        );
        // 900 by 150 at 1.5 is 600 by 100: at 1 that is the corner of the
        // limits.
        assert_eq!(
            size_at(base, rules, HostSize::new(900, 150), 1.5, 1.0),
            HostSize::new(600, 100)
        );
        // Beyond the maximum, the maximum.
        assert_eq!(
            size_at(base, rules, HostSize::new(1000, 1000), 1.0, 1.0),
            HostSize::new(600, 400)
        );
    }

    #[test]
    fn window_errors_become_editor_errors() {
        assert_eq!(
            editor_error(WindowError::Unsupported(WindowApi::X11)),
            EditorError::Unsupported(WindowApi::X11)
        );
        assert_eq!(
            editor_error(WindowError::Closed),
            EditorError::Platform("the window was destroyed".into())
        );
    }

    #[test]
    fn a_host_without_a_loop_is_said_so() {
        assert_eq!(
            editor_error(WindowError::NoHostLoop),
            EditorError::NoHostLoop
        );
    }

    #[test]
    fn a_view_counts_in_points_and_other_parents_in_pixels() {
        assert_eq!(Unit::of(WindowApi::Cocoa), Unit::Points);
        assert_eq!(Unit::of(WindowApi::Win32), Unit::Pixels);
        assert_eq!(Unit::of(WindowApi::X11), Unit::Pixels);
        let size = HostSize::new(440, 210);
        // Pixels are pixels at every scale.
        assert_eq!(
            Unit::Pixels.to_device(size, 2.0),
            PhysicalSize::new(440, 210)
        );
        assert_eq!(
            Unit::Pixels.of_device(PhysicalSize::new(440, 210), 2.0),
            size
        );
        // A point is as many device pixels as the scale says, both ways.
        for scale in [1.0, 1.5, 2.0, 3.0] {
            let device = Unit::Points.to_device(size, scale);
            assert_eq!(
                device,
                PhysicalSize::new((440.0 * scale) as u32, (210.0 * scale) as u32)
            );
            assert_eq!(Unit::Points.of_device(device, scale), size, "{scale}");
        }
        // Never more device pixels than the interface can draw, nor fewer
        // than one.
        let huge = HostSize::new(u32::MAX, 1);
        assert_eq!(
            Unit::Points.to_device(huge, 2.0),
            PhysicalSize::new(MAX_BUFFER_SIDE, 2)
        );
        assert_eq!(
            Unit::Points.of_device(PhysicalSize::new(1, 1), 3.0),
            HostSize::new(1, 1)
        );
        assert_eq!(Unit::Points.limit(2.0), MAX_BUFFER_SIDE / 2);
        assert_eq!(Unit::Pixels.limit(2.0), MAX_BUFFER_SIDE);
        assert_eq!(Unit::Points.scale(2.0), 1.0);
        assert_eq!(Unit::Pixels.scale(2.0), 2.0);
    }

    #[test]
    fn the_native_backend_takes_each_systems_own_parents() {
        assert_eq!(Backend::Native.supports(WindowApi::Win32), cfg!(windows));
        assert_eq!(
            Backend::Native.supports(WindowApi::Cocoa),
            cfg!(target_os = "macos")
        );
        assert_eq!(
            Backend::Native.supports(WindowApi::X11),
            cfg!(target_os = "linux")
        );
        for api in [WindowApi::Win32, WindowApi::Cocoa, WindowApi::X11] {
            assert!(Backend::Headless.supports(api));
        }
    }
}
