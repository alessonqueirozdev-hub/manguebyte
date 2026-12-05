//! The editors of Mangue Pluck and Mangue Duck, hosted through CLAP and
//! through VST 3 in views of an application's window on macOS (ADR 0028,
//! part 3).
//!
//! This test is an application, and `manguebyte-host` is its plugin host:
//! it loads the shared libraries cargo builds for the two example plugins,
//! makes a window with a view for each editor to go in, and runs the main
//! run loop, on which the editors' views draw and their timers fire, calling
//! `pump` between turns as an application does. Everything the plugin does
//! goes through the real C and COM interfaces of the format.
//!
//! Nothing is read from the screen: the editor's view is asked to draw into
//! a bitmap, as the window probe does, and presses and drags are `NSEvent`s
//! sent through the window, which hands them to the view under them as it
//! would the system's.
//!
//! What it proves, for each format and each plugin:
//!
//! - the editor opens inside the application's view, at its top-left
//!   corner, at its size in points, and draws: the pixels its view draws are
//!   the ones the same editor draws in a window of no system (Mangue Duck,
//!   exactly), at the machine's backing scale factor and in a window whose
//!   factor is 2, where the view is twice as many device pixels as points;
//! - a new scale from the host changes nothing, since points are the
//!   system's to scale, and a fixed editor keeps its size;
//! - a drag through the window is a gesture that reaches the host through
//!   `pump`, and reaches the plugin's processor: Mangue Pluck reports it in a
//!   block of its audio half, Mangue Duck ducks by the new depth from the
//!   first frame of the next block (VST 3) or answers a flush (CLAP);
//! - the editor closes and opens again twenty times and leaves nothing
//!   behind: no view, no timer;
//! - the editor of a plugin that is dropped with it open goes with it, and a
//!   parent view destroyed under an open editor is survived;
//! - two plugin binaries, with their editors open at once in one process,
//!   draw their own pictures and keep their own edits.
//!
//! AppKit works on a process's first thread only, so this test has no
//! harness: `main` runs the checks one after another and fails if any does.
//! On other systems it does nothing.

fn main() -> std::process::ExitCode {
    #[cfg(all(target_os = "macos", feature = "clap", feature = "vst3", not(miri)))]
    {
        macos::main()
    }
    #[cfg(not(all(target_os = "macos", feature = "clap", feature = "vst3", not(miri))))]
    {
        println!("macOS only: nothing to check on this system");
        std::process::ExitCode::SUCCESS
    }
}

#[cfg(all(target_os = "macos", feature = "clap", feature = "vst3", not(miri)))]
mod common;

#[cfg(all(target_os = "macos", feature = "clap", feature = "vst3", not(miri)))]
mod macos {
    use std::panic;
    use std::process::ExitCode;
    use std::time::{Duration, Instant};

    use manguebyte_core::{AudioBuffer, ParamId};
    use manguebyte_dsp::event::EventBuffer;
    use manguebyte_dsp::{ProcessContext, Processor, Transport};
    use manguebyte_gui::HeadlessEditor;
    use manguebyte_host::clap::{ClapLibrary, ClapPlugin, HostEvent as ClapEvent, OutputKind};
    use manguebyte_host::editor::{EditorRequest, EditorSize, ParentWindow};
    use manguebyte_host::vst3::{HostEvent as Vst3Event, Vst3Error, Vst3Module, Vst3Plugin};
    use manguebyte_plugin::Plugin;
    use manguebyte_plugin::editor::testing::RecordingEditorHost;
    use manguebyte_plugin::editor::{EditorContext, EditorSpec};
    use manguebyte_ui::Role;
    use manguebyte_window::PhysicalPoint;
    use manguebyte_window::macos::testing::{self, ButtonAction, Host};

    use super::common;

    pub(super) fn main() -> ExitCode {
        let checks: &[(&str, fn())] = &[
            (
                "the_editors_open_draw_close_and_reopen_in_both_formats",
                the_editors_open_draw_close_and_reopen_in_both_formats,
            ),
            ("the_editor_draws_what_it_draws_without_a_window", || {
                the_editor_draws_what_it_draws_without_a_window(Backing::Machine)
            }),
            (
                "the_editor_draws_in_device_pixels_in_a_window_of_scale_2",
                || the_editor_draws_what_it_draws_without_a_window(Backing::Two),
            ),
            (
                "a_drag_in_mangue_plucks_clap_editor_reaches_its_processor",
                a_drag_in_mangue_plucks_clap_editor_reaches_its_processor,
            ),
            (
                "a_drag_in_mangue_ducks_clap_editor_reaches_it_by_a_flush",
                || a_drag_in_mangue_ducks_clap_editor_reaches_it_by_a_flush(Backing::Machine),
            ),
            ("a_drag_at_scale_2_is_placed_in_points", || {
                a_drag_in_mangue_ducks_clap_editor_reaches_it_by_a_flush(Backing::Two)
            }),
            (
                "a_drag_in_mangue_ducks_vst3_editor_reaches_the_hosted_processor",
                a_drag_in_mangue_ducks_vst3_editor_reaches_the_hosted_processor,
            ),
            (
                "two_binaries_in_one_process_draw_and_edit_on_their_own",
                two_binaries_in_one_process_draw_and_edit_on_their_own,
            ),
            (
                "a_parent_destroyed_under_an_open_editor_is_survived",
                a_parent_destroyed_under_an_open_editor_is_survived,
            ),
        ];
        let mut failed = Vec::new();
        for (name, check) in checks {
            let passed = panic::catch_unwind(check).is_ok();
            println!("test {name} ... {}", if passed { "ok" } else { "FAILED" });
            if !passed {
                failed.push(*name);
            }
        }
        if failed.is_empty() {
            println!("test result: ok. {} passed", checks.len());
            ExitCode::SUCCESS
        } else {
            println!("test result: FAILED. {failed:?}");
            ExitCode::FAILURE
        }
    }

    /// The two plugins: the crate that builds each, its id, and its
    /// editor's size in points, written out. Only Mangue Duck's crate is
    /// linked into this executable (for the picture its editor draws with no
    /// window): two plugin crates in one executable would clash on their
    /// exported entry points, so Mangue Pluck's constants are not named.
    const PLUGINS: [(&str, &str, (u32, u32)); 2] = [
        ("mangue_pluck", "org.manguebyte.pluck", (520, 160)),
        ("mangue_duck", "org.manguebyte.duck", (440, 210)),
    ];

    /// The background of the editors' theme.
    const BACKGROUND: [u8; 3] = [0x10, 0x11, 0x16];

    /// What a check waits for at most.
    const PATIENCE: Duration = Duration::from_secs(10);

    /// The room around an editor in the application's view, in points.
    const MARGIN: u32 = 20;

    /// Six knobs in a row under Mangue Pluck's title, each 76 points wide:
    /// the second one's middle, and around it.
    const PLUCK_KNOB: [(i32, i32); 4] = [(134, 96), (134, 80), (134, 112), (134, 70)];

    /// The backing scale factor of a check's window.
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Backing {
        /// The screen's.
        Machine,
        /// 2, which the window says whatever the screen is.
        Two,
    }

    /// A window of the application's with a view of `size` points plus a
    /// margin, for an editor of `size` to go in.
    fn host(backing: Backing, size: EditorSize) -> Host {
        let (width, height) = (
            f64::from(size.width + MARGIN),
            f64::from(size.height + MARGIN),
        );
        match backing {
            Backing::Machine => Host::new(width, height),
            Backing::Two => Host::with_backing_scale_of_2(width, height),
        }
        .expect("a window to host the editor")
    }

    // --- A plugin in either format ------------------------------------------

    /// What a hosted editor tells the application, in either format.
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Seen {
        Begin(ParamId),
        Value(ParamId, f64),
        End(ParamId),
        Resize(EditorSize),
        Closed,
    }

    /// A hosted plugin, CLAP or VST 3, with the calls an application makes
    /// for its editor.
    enum Plug {
        Clap(Box<ClapPlugin>),
        Vst3(Box<Vst3Plugin>),
    }

    impl Plug {
        /// Opens the editor in `host`'s view, with the scale an application
        /// on macOS gives: none, since sizes are points.
        fn open(&mut self, host: &Host) -> Result<EditorSize, String> {
            self.open_at(host.parent(), None)
        }

        fn open_at(
            &mut self,
            parent: ParentWindow,
            scale: Option<f64>,
        ) -> Result<EditorSize, String> {
            testing::in_pool(|| match self {
                Plug::Clap(plugin) => plugin.open_editor(parent, scale).map_err(|e| e.to_string()),
                Plug::Vst3(plugin) => plugin.open_editor(parent, scale).map_err(|e| e.to_string()),
            })
        }

        fn close(&mut self) {
            testing::in_pool(|| match self {
                Plug::Clap(plugin) => plugin.close_editor(),
                Plug::Vst3(plugin) => plugin.close_editor(),
            });
        }

        fn is_open(&self) -> bool {
            match self {
                Plug::Clap(plugin) => plugin.is_editor_open(),
                Plug::Vst3(plugin) => plugin.is_editor_open(),
            }
        }

        fn size(&self) -> Option<EditorSize> {
            match self {
                Plug::Clap(plugin) => plugin.editor_size(),
                Plug::Vst3(plugin) => plugin.editor_size(),
            }
        }

        fn set_size(&mut self, size: EditorSize) -> Result<EditorSize, String> {
            testing::in_pool(|| match self {
                Plug::Clap(plugin) => plugin.set_editor_size(size).map_err(|e| e.to_string()),
                Plug::Vst3(plugin) => plugin.set_editor_size(size).map_err(|e| e.to_string()),
            })
        }

        fn next_timer(&self) -> Option<Instant> {
            match self {
                Plug::Clap(plugin) => plugin.next_editor_timer(),
                Plug::Vst3(plugin) => plugin.next_editor_timer(),
            }
        }

        /// The editor's part of what `pump` reports.
        fn pump(&mut self) -> Vec<Seen> {
            testing::in_pool(|| self.pumped())
        }

        fn pumped(&mut self) -> Vec<Seen> {
            match self {
                Plug::Clap(plugin) => plugin
                    .pump()
                    .into_iter()
                    .filter_map(|event| match event {
                        ClapEvent::GestureBegin { param } => Some(Seen::Begin(param)),
                        ClapEvent::ParamValue { param, value } => Some(Seen::Value(param, value)),
                        ClapEvent::GestureEnd { param } => Some(Seen::End(param)),
                        ClapEvent::Editor(EditorRequest::Resize(size)) => Some(Seen::Resize(size)),
                        ClapEvent::Editor(EditorRequest::Closed) => Some(Seen::Closed),
                        _ => None,
                    })
                    .collect(),
                Plug::Vst3(plugin) => plugin
                    .pump()
                    .into_iter()
                    .filter_map(|event| match event {
                        Vst3Event::GestureBegin { param } => Some(Seen::Begin(param)),
                        Vst3Event::ParamValue { param, value } => Some(Seen::Value(param, value)),
                        Vst3Event::GestureEnd { param } => Some(Seen::End(param)),
                        Vst3Event::Editor(EditorRequest::Resize(size)) => Some(Seen::Resize(size)),
                        Vst3Event::Editor(EditorRequest::Closed) => Some(Seen::Closed),
                        _ => None,
                    })
                    .collect(),
            }
        }

        /// The host's view of a parameter's value, in the format's own
        /// scale.
        fn value(&self, param: ParamId) -> Option<f64> {
            match self {
                Plug::Clap(plugin) => plugin.param_value(param),
                Plug::Vst3(plugin) => plugin.param_value(param),
            }
        }

        /// The id the format gives the parameter called `name`: VST 3 keeps
        /// the top half of the range for hosts.
        fn param(&self, name: &str) -> ParamId {
            let id = ParamId::from_name(name);
            match self {
                Plug::Clap(_) => id,
                Plug::Vst3(_) => common::vst3_id(id),
            }
        }

        fn format(&self) -> &'static str {
            match self {
                Plug::Clap(_) => "CLAP",
                Plug::Vst3(_) => "VST 3",
            }
        }
    }

    /// The shared libraries of one example plugin, loaded once for both
    /// formats.
    struct Binary {
        crate_name: &'static str,
        id: &'static str,
        size: EditorSize,
        clap: ClapLibrary,
        vst3: Vst3Module,
    }

    impl Binary {
        fn load(index: usize) -> Binary {
            let (crate_name, id, (width, height)) = PLUGINS[index];
            let path = common::built_library(crate_name);
            Binary {
                crate_name,
                id,
                size: EditorSize::new(width, height),
                clap: common::load(&path).expect("the plugin loads"),
                vst3: common::load_vst3(&path).expect("the plugin loads"),
            }
        }

        fn clap(&self) -> Plug {
            Plug::Clap(Box::new(
                self.clap.create(self.id).expect("the plugin is created"),
            ))
        }

        fn vst3(&self) -> Plug {
            let class = self.vst3.classes()[0].id;
            Plug::Vst3(Box::new(
                self.vst3.create(class).expect("the plugin is created"),
            ))
        }

        /// A plugin of each format.
        fn both(&self) -> [Plug; 2] {
            [self.clap(), self.vst3()]
        }
    }

    // --- The application's loop ---------------------------------------------

    /// One turn of an application's loop over `plugs`: the main run loop
    /// runs a little, so that views draw and timers fire, then each plugin
    /// is pumped, which fires the host's timers that are due. What each
    /// reported goes to `seen`.
    fn turn(plugs: &mut [&mut Plug], seen: &mut [Vec<Seen>]) {
        testing::pump(Duration::from_millis(5));
        for (index, plug) in plugs.iter_mut().enumerate() {
            seen[index].extend(plug.pump());
        }
    }

    /// Runs the loop over `plugs` for `duration`, and returns what each
    /// reported.
    fn run_all(plugs: &mut [&mut Plug], duration: Duration) -> Vec<Vec<Seen>> {
        let mut seen = vec![Vec::new(); plugs.len()];
        let end = Instant::now() + duration;
        while Instant::now() < end {
            turn(plugs, &mut seen);
        }
        seen
    }

    /// Runs the loop over one plugin for `duration`.
    fn run(plug: &mut Plug, duration: Duration) -> Vec<Seen> {
        run_all(&mut [plug], duration).remove(0)
    }

    /// Runs the loop over `plug` until `done` is true, or [`PATIENCE`]
    /// passes. Returns what it reported.
    fn run_until(plug: &mut Plug, mut done: impl FnMut(&[Seen]) -> bool) -> Vec<Seen> {
        let mut seen = vec![Vec::new()];
        let end = Instant::now() + PATIENCE;
        while Instant::now() < end && !done(&seen[0]) {
            turn(&mut [&mut *plug], &mut seen);
        }
        seen.remove(0)
    }

    // --- Pictures -----------------------------------------------------------

    /// The red, green and blue of every pixel the editor's view, the first
    /// view in `host`'s, draws into a bitmap.
    fn pixels(host: &Host) -> Vec<[u8; 3]> {
        host.child_pixels(0)
            .map(|pixmap| {
                pixmap
                    .data()
                    .chunks_exact(4)
                    .map(|p| [p[0], p[1], p[2]])
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Runs `plug` until the editor in `host` has drawn: its corner is the
    /// theme's background, more than one colour is on show, and the picture
    /// is the same 120 ms later. Returns the picture.
    fn drawn(host: &Host, plug: &mut Plug) -> Vec<[u8; 3]> {
        let mut picture = Vec::new();
        run_until(plug, |_| {
            picture = pixels(host);
            picture.first() == Some(&BACKGROUND) && picture.iter().any(|&pixel| pixel != BACKGROUND)
        });
        run(plug, Duration::from_millis(120));
        let settled = pixels(host);
        if settled != picture {
            // Still drawing: once more, after the editor has had its time.
            run(plug, Duration::from_millis(400));
            picture = pixels(host);
        } else {
            picture = settled;
        }
        assert_eq!(picture.first(), Some(&BACKGROUND), "the editor drew");
        assert!(
            picture.iter().any(|&pixel| pixel != BACKGROUND),
            "the editor drew more than its background"
        );
        picture
    }

    /// Whether two pictures are the same, without printing them when not.
    fn same(a: &[[u8; 3]], b: &[[u8; 3]]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a == b)
    }

    /// The one view inside `host`'s: at the top-left corner, `size` points,
    /// and shown.
    fn editor_view(host: &Host, size: EditorSize, what: &str) {
        let frames = host.child_frames();
        assert_eq!(frames.len(), 1, "{what}: one view inside the parent");
        let [left, bottom, width, height] = frames[0];
        assert_eq!(
            (width, height),
            (f64::from(size.width), f64::from(size.height)),
            "{what}: the view is the editor's size in points"
        );
        assert_eq!(
            (left, bottom),
            (0.0, f64::from(MARGIN)),
            "{what}: the view is at the top-left corner"
        );
        assert_eq!(host.child_is_hidden(0), Some(false), "{what}: shown");
    }

    /// Nothing of an editor is left: no view in `host`'s, no timer.
    fn nothing_left(host: &Host, plug: &Plug, what: &str) {
        assert!(!plug.is_open(), "{what}");
        assert_eq!(plug.size(), None, "{what}");
        assert_eq!(plug.next_timer(), None, "{what}: a timer is left");
        assert_eq!(host.children(), 0, "{what}: a view is left");
    }

    /// What the Mangue Duck editor, which this executable links, draws at
    /// `scale` in a window of no system, before anything has happened to
    /// it, and where its depth knob is in it, in points.
    fn duck_drawn_without_a_window(scale: f64) -> (Vec<[u8; 3]>, (i32, i32)) {
        thread_local! {
            static OPENED: std::cell::RefCell<Option<HeadlessEditor>> =
                const { std::cell::RefCell::new(None) };
        }
        let spec = mangue_duck::Duck::new()
            .editor_spec()
            .on_headless_open(|editor| OPENED.with(|slot| *slot.borrow_mut() = Some(editor)));
        let recorder = std::rc::Rc::new(RecordingEditorHost::new());
        let (context, link) = EditorContext::attach(recorder);
        let parent = ParentWindow::win32(0x10).expect("not null");
        let mut editor = spec.open(parent, Some(scale), context).expect("it opens");
        let ui = OPENED
            .with(|slot| slot.borrow_mut().take())
            .expect("the hook ran");
        editor.set_visible(true);
        ui.tick();
        let shown = ui.shown().expect("it shows a picture");
        let knob = ui
            .find(Role::Slider, "Depth")
            .expect("a depth knob")
            .bounds
            .center();
        let picture = shown
            .data()
            .chunks_exact(4)
            .map(|p| [p[0], p[1], p[2]])
            .collect();
        drop(editor);
        drop(link);
        (picture, (knob.x as i32, knob.y as i32))
    }

    // --- Checks ---------------------------------------------------------------

    /// Opens, draws, rescales, closes, and opens again twenty times the
    /// editor of `plug`, which is `binary`'s plugin in one of the formats.
    fn editor_through_its_life(binary: &Binary, mut plug: Plug) {
        let what = format!("{} ({})", binary.crate_name, plug.format());
        let size = binary.size;
        let host = host(Backing::Machine, size);
        nothing_left(&host, &plug, &what);

        // Opened: its size in points, one view, shown.
        assert_eq!(plug.open(&host), Ok(size), "{what}");
        assert!(plug.is_open());
        assert_eq!(plug.size(), Some(size), "{what}");
        // An editor that is open is not opened again.
        assert!(plug.open(&host).is_err(), "{what}");
        assert!(plug.is_open(), "{what}");
        editor_view(&host, size, &what);
        let first = drawn(&host, &mut plug);
        let device = (host.scale() * f64::from(size.width)).round()
            * (host.scale() * f64::from(size.height)).round();
        assert_eq!(first.len(), device as usize, "{what}: device pixels");
        // No request for a size or a close while it draws.
        let quiet = run(&mut plug, Duration::from_millis(250));
        assert_eq!(quiet, [], "{what}");
        assert!(
            same(&pixels(&host), &first),
            "{what}: the picture changed with nothing happening"
        );

        // A new scale is the system's to give in points: the CLAP host does
        // not pass it on, and the VST 3 editor refuses it. Either way the
        // editor stays as it is and asks for nothing.
        let rescaled = testing::in_pool(|| match &mut plug {
            Plug::Clap(plugin) => plugin.set_editor_scale(2.0).map_err(|e| e.to_string()),
            Plug::Vst3(plugin) => match plugin.set_editor_scale(2.0) {
                Err(Vst3Error::EditorRefused("setContentScaleFactor")) => Ok(()),
                other => other.map_err(|e| e.to_string()),
            },
        });
        assert_eq!(rescaled, Ok(()), "{what}");
        let quiet = run(&mut plug, Duration::from_millis(100));
        assert_eq!(quiet, [], "{what}");
        assert_eq!(plug.size(), Some(size), "{what}");
        editor_view(&host, size, &what);

        // Of fixed size: given its own size it keeps it, and given another
        // it keeps its own too.
        assert_eq!(plug.set_size(size), Ok(size), "{what}");
        let other = EditorSize::new(size.width + 10, size.height);
        match plug.set_size(other) {
            Ok(kept) => assert_eq!(kept, size, "{what}"),
            Err(error) => assert_eq!(
                error,
                Vst3Error::EditorRefused("onSize").to_string(),
                "{what}"
            ),
        }
        editor_view(&host, size, &what);

        // Closed: everything goes.
        plug.close();
        run(&mut plug, Duration::from_millis(50));
        nothing_left(&host, &plug, &what);
        plug.close();

        // Opened and closed twenty times, drawing the same picture each
        // time.
        for round in 0..20 {
            let at = format!("{what}, round {round}");
            assert_eq!(plug.open(&host), Ok(size), "{at}");
            editor_view(&host, size, &at);
            assert!(
                same(&drawn(&host, &mut plug), &first),
                "{at}: another picture than the first"
            );
            plug.close();
            nothing_left(&host, &plug, &at);
        }

        // Dropped with the editor open: the editor goes with it.
        assert_eq!(plug.open(&host), Ok(size), "{what}");
        drawn(&host, &mut plug);
        testing::in_pool(|| drop(plug));
        assert_eq!(host.children(), 0, "{what}: dropped");
    }

    fn the_editors_open_draw_close_and_reopen_in_both_formats() {
        for index in 0..PLUGINS.len() {
            let binary = Binary::load(index);
            for plug in binary.both() {
                editor_through_its_life(&binary, plug);
            }
        }
    }

    fn the_editor_draws_what_it_draws_without_a_window(backing: Backing) {
        let binary = Binary::load(1);
        let size = binary.size;
        for mut plug in binary.both() {
            let what = plug.format();
            let host = host(backing, size);
            let scale = host.scale();
            if backing == Backing::Two {
                assert_eq!(scale, 2.0);
            }
            let (expected, _) = duck_drawn_without_a_window(scale);
            // The host offers its scale too; in a view it is not taken.
            assert_eq!(plug.open_at(host.parent(), Some(scale)), Ok(size), "{what}");
            editor_view(&host, size, what);
            let shown = drawn(&host, &mut plug);
            assert_eq!(shown.len(), expected.len(), "{what}: device pixels");
            let wrong = shown
                .iter()
                .zip(&expected)
                .filter(|(shown, expected)| shown != expected)
                .count();
            assert_eq!(wrong, 0, "{what}: pixels differ from the editor's own");
            plug.close();
            nothing_left(&host, &plug, what);
        }
    }

    /// Drags the knob of the editor in `host` up by 30 points from each of
    /// `spots` (points of the editor, from its top-left corner) in turn,
    /// until one is a knob, and returns what the editor reported meanwhile.
    ///
    /// The button goes through the window, which hands it to the view under
    /// it; the application's loop runs between the steps so that the editor
    /// hears each as it would.
    fn drag(
        host: &Host,
        plug: &mut Plug,
        spots: &[(i32, i32)],
        mut after_drag: impl FnMut(&mut Plug) -> Vec<Seen>,
    ) -> Vec<Seen> {
        let scale = host.scale();
        let at = |x: i32, y: i32| {
            PhysicalPoint::new(
                (f64::from(x) * scale).round() as i32,
                (f64::from(y) * scale).round() as i32,
            )
        };
        for &(x, y) in spots {
            let mut seen = Vec::new();
            assert!(host.child_mouse(0, ButtonAction::Press, at(x, y)));
            seen.extend(run(plug, Duration::from_millis(30)));
            for step in 1..=6 {
                assert!(host.child_mouse(0, ButtonAction::Drag, at(x, y - 5 * step)));
                seen.extend(run(plug, Duration::from_millis(20)));
            }
            assert!(host.child_mouse(0, ButtonAction::Release, at(x, y - 30)));
            seen.extend(run(plug, Duration::from_millis(60)));
            seen.extend(after_drag(plug));
            seen.extend(run(plug, Duration::from_millis(20)));
            if seen.iter().any(|event| matches!(event, Seen::Begin(_))) {
                return seen;
            }
        }
        panic!("no knob at any of {spots:?}");
    }

    /// The one gesture in `seen`: the parameter and the last value it set.
    fn gesture(seen: &[Seen]) -> (ParamId, f64) {
        let edits: Vec<&Seen> = seen
            .iter()
            .filter(|event| matches!(event, Seen::Begin(_) | Seen::Value(..) | Seen::End(_)))
            .collect();
        let (Some(Seen::Begin(param)), Some(last)) = (edits.first().copied(), edits.last()) else {
            panic!("a gesture begins first: {edits:?}");
        };
        assert_eq!(**last, Seen::End(*param), "{edits:?}");
        let values: Vec<f64> = edits
            .iter()
            .filter_map(|event| match **event {
                Seen::Value(of, value) => {
                    assert_eq!(of, *param, "{edits:?}");
                    Some(value)
                }
                _ => None,
            })
            .collect();
        (*param, *values.last().expect("a value inside the gesture"))
    }

    fn a_drag_in_mangue_plucks_clap_editor_reaches_its_processor() {
        let binary = Binary::load(0);
        let size = binary.size;
        let Plug::Clap(mut plugin) = binary.clap() else {
            unreachable!()
        };
        let mut processor = plugin.activate(48_000.0, 256).expect("it activates");
        let mut plug = Plug::Clap(plugin);
        let host = host(Backing::Machine, size);
        assert_eq!(plug.open(&host), Ok(size));
        drawn(&host, &mut plug);

        // Started, so that edits are sent while processing.
        let mut block = AudioBuffer::<f32>::new(2, 256);
        processor.process_with(&mut block, &ProcessContext::empty());

        let mut reported = false;
        let seen = drag(&host, &mut plug, &PLUCK_KNOB, |_| {
            // The edit reaches the processor with the next block, which
            // reports it.
            processor.process_with(&mut block, &ProcessContext::empty());
            reported |= processor
                .output_events()
                .iter()
                .any(|event| matches!(event.kind, OutputKind::GestureBegin { .. }));
            Vec::new()
        });
        let (param, value) = gesture(&seen);
        assert!(reported, "the processor reported the gesture");
        assert_eq!(plug.value(param), Some(value));
        drop(processor);
        plug.close();
        testing::in_pool(|| drop(plug));
    }

    fn a_drag_in_mangue_ducks_clap_editor_reaches_it_by_a_flush(backing: Backing) {
        let binary = Binary::load(1);
        let size = binary.size;
        let mut plug = binary.clap();
        let host = host(backing, size);
        assert_eq!(plug.open(&host), Ok(size));
        editor_view(&host, size, "duck");
        drawn(&host, &mut plug);

        // The depth knob, where the same editor has it in a window of no
        // system, and around its middle. Points are the same at any scale.
        let (_, (x, y)) = duck_drawn_without_a_window(1.0);
        let default = {
            let Plug::Clap(plugin) = &plug else {
                unreachable!()
            };
            plugin
                .params()
                .iter()
                .map(|info| (info.id, plugin.param_value(info.id)))
                .collect::<Vec<_>>()
        };
        let seen = drag(
            &host,
            &mut plug,
            &[(x, y), (x, y + 10), (x, y - 10)],
            |_| Vec::new(),
        );
        let (param, value) = gesture(&seen);
        assert_eq!(param, plug.param("depth"), "{seen:?}");
        let was = default
            .iter()
            .find(|(id, _)| *id == param)
            .and_then(|(_, value)| *value)
            .expect("a parameter the plugin lists");
        assert!(value > was, "the knob went up from {was} to {value}");
        assert_eq!(plug.value(param), Some(value));
        plug.close();
    }

    const RATE: f64 = 48_000.0;
    const BLOCK: usize = 4_800;

    /// One block of a constant 1.0 in, with the sidechain at full scale,
    /// which Mangue Duck answers by ducking by its depth. Returns the first
    /// and the last sample out of the first channel.
    fn block(processor: &mut impl Processor<f32>) -> (f32, f32) {
        let events = EventBuffer::with_capacity(4);
        let transport = Transport::playing_at(120.0);
        let mut side = AudioBuffer::<f32>::new(2, BLOCK);
        let mut audio = AudioBuffer::<f32>::new(2, BLOCK);
        for channel in side.iter_channels_mut().chain(audio.iter_channels_mut()) {
            channel.fill(1.0);
        }
        let context = ProcessContext::new(&events, &transport).with_sidechain(&side);
        processor.process_with(&mut audio, &context);
        let out = audio.channel(0);
        (out[0], out[BLOCK - 1])
    }

    fn gain_of_db(db: f64) -> f32 {
        10f64.powf(db / 20.0) as f32
    }

    fn a_drag_in_mangue_ducks_vst3_editor_reaches_the_hosted_processor() {
        let binary = Binary::load(1);
        let size = binary.size;
        let Plug::Vst3(mut plugin) = binary.vst3() else {
            unreachable!()
        };
        let depth = common::vst3_id(ParamId::from_name("depth"));
        let mut processor = plugin.activate(RATE, BLOCK).expect("it activates");
        plugin.pump();

        // Ducked by the default depth, 12 dB, once the follower settles.
        let mut settled = (0.0, 0.0);
        for _ in 0..5 {
            settled = block(&mut processor);
        }
        assert!((settled.1 - gain_of_db(-12.0)).abs() < 1e-4, "{settled:?}");

        let mut plug = Plug::Vst3(plugin);
        let host = host(Backing::Machine, size);
        assert_eq!(plug.open(&host), Ok(size));
        drawn(&host, &mut plug);

        // The depth knob, where the same editor has it in a window of no
        // system. The controller shows the edit at once; the processor
        // hears it from the first frame of the block after the host passes
        // it on, which `pump` does, and no sooner.
        let (_, (x, y)) = duck_drawn_without_a_window(1.0);
        let seen = drag(
            &host,
            &mut plug,
            &[(x, y), (x, y + 10), (x, y - 10)],
            |_| Vec::new(),
        );
        let (param, value) = gesture(&seen);
        assert_eq!(param, depth, "{seen:?}");
        assert!(value > 0.4, "{value}");
        let Plug::Vst3(plugin) = &mut plug else {
            unreachable!()
        };
        let db = plugin
            .normalized_to_plain(depth, value)
            .expect("the plugin says what the value is");
        assert!(db > 12.0, "{db}");

        // The follower has settled, so the gain steps to the new depth at
        // once.
        let after = block(&mut processor);
        let expected = gain_of_db(-db);
        assert!((after.0 - expected).abs() < 1e-4, "{after:?} for {db} dB");
        assert!((after.1 - expected).abs() < 1e-4, "{after:?} for {db} dB");

        plug.close();
        drop(processor);
        let Plug::Vst3(mut plugin) = plug else {
            unreachable!()
        };
        plugin.deactivate().expect("it deactivates");
        assert_eq!(plugin.lost_events(), 0);
    }

    fn two_binaries_in_one_process_draw_and_edit_on_their_own() {
        let pluck = Binary::load(0);
        let duck = Binary::load(1);
        // Each format opens both at once, from the same two files.
        for format in 0..2 {
            let (mut first, mut second) = if format == 0 {
                (pluck.clap(), duck.clap())
            } else {
                (pluck.vst3(), duck.vst3())
            };
            let what = first.format();
            let left = host(Backing::Machine, pluck.size);
            let right = host(Backing::Machine, duck.size);
            assert_eq!(first.open(&left), Ok(pluck.size), "{what}");
            assert_eq!(second.open(&right), Ok(duck.size), "{what}");
            editor_view(&left, pluck.size, what);
            editor_view(&right, duck.size, what);
            // Both run from the one loop at once, and each draws its own.
            run_all(&mut [&mut first, &mut second], Duration::from_millis(300));
            let pluck_picture = drawn(&left, &mut first);
            let duck_picture = drawn(&right, &mut second);
            assert_ne!(pluck_picture.len(), duck_picture.len());

            // An edit in one reaches the one, and not the other.
            let depth = second.param("depth");
            let depth_before = second.value(depth);
            let seen = drag(&left, &mut first, &PLUCK_KNOB, |_| Vec::new());
            let _ = gesture(&seen);
            let quiet = run(&mut second, Duration::from_millis(100));
            assert_eq!(quiet, [], "{what}: nothing came of the other editor");
            assert_eq!(second.value(depth), depth_before, "{what}");
            assert!(
                same(&pixels(&right), &duck_picture),
                "{what}: the other editor's picture changed"
            );

            // Closed in either order, with the other still drawing.
            if format == 0 {
                first.close();
                run(&mut second, Duration::from_millis(100));
                second.close();
            } else {
                second.close();
                run(&mut first, Duration::from_millis(100));
                first.close();
            }
            nothing_left(&left, &first, what);
            nothing_left(&right, &second, what);
        }
    }

    fn a_parent_destroyed_under_an_open_editor_is_survived() {
        let binary = Binary::load(0);
        let size = binary.size;
        for mut plug in binary.both() {
            let what = plug.format();
            let host = host(Backing::Machine, size);
            assert_eq!(plug.open(&host), Ok(size), "{what}");
            drawn(&host, &mut plug);

            // The application's view goes first, with the editor in it.
            host.destroy_parent();
            let seen = run(&mut plug, Duration::from_millis(300));
            assert!(
                host.parent_is_destroyed(),
                "{what}: something still holds the application's view"
            );
            if let Plug::Clap(_) = plug {
                // A CLAP plugin tells the host its editor is gone.
                assert!(seen.contains(&Seen::Closed), "{what}: {seen:?}");
            }
            plug.close();
            assert_eq!(plug.next_timer(), None, "{what}");
            drop(host);

            // And the plugin opens an editor again, in a new view.
            let again = self::host(Backing::Machine, size);
            assert_eq!(plug.open(&again), Ok(size), "{what}");
            editor_view(&again, size, what);
            drawn(&again, &mut plug);
            plug.close();
            nothing_left(&again, &plug, what);
        }
    }
}
