# Changelog

What changed in Manguebyte, newest first. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/). Before 1.0, a minor version may
break the API.

## Unreleased

### Plugin formats

- A plugin's latency and tail may change while it runs (ADR 0033, items 22
  and 48): every wrapper asks `Plugin::latency_samples` and `tail_samples`
  again after each block, through the new `manguebyte_plugin::Timing`, and
  tells the host in the format's own way. CLAP asks the host to restart the
  plugin when the latency moved (it may only change at activation, so
  `latency.get` keeps its old answer until the next `activate`, which reads
  the new one and calls `latency.changed`) and calls `tail.changed` for the
  tail, which it stores for `tail.get` at once; VST 3 answers
  `getLatencySamples` and `getTailSamples` at once and calls
  `restartComponent(kLatencyChanged)`, in the same call as pending parameter
  titles, at the next call that can carry it; an Audio Unit notifies the
  listeners of `kAudioUnitProperty_Latency` and `TailTime`; LV2 writes its
  latency port after every `run` and has no tail. `Harness::latency`,
  `tail`, `take_latency_reports` and `take_tail_reports` show what a host
  would have been told, so a convolution that swaps to an engine with
  another latency is tested without a host.
- Auxiliary input buses (ADR 0037, item 110): `Plugin::AUX_INPUTS` lists
  `AuxInput` buses (name, width, on by default) after the main input and the
  sidechain, and `Plugin::process_with_inputs` gives them in an `AuxInputs`,
  where a bus the host switched off is `None` and one switched on with
  nothing routed is silent. CLAP offers them as audio ports switched by
  `audio-ports-activation`; VST 3 as auxiliary buses switched by
  `activateBus`. `Harness::process_with_aux_inputs` and
  `set_aux_input_active` test them without a host. Audio Units, LV2 and the
  standalone runner do not carry inputs yet and give the plugin every one as
  off (item 142). Nothing breaks: the trait gained a constant and a method,
  both defaulted.
- Factory presets (ADR 0034): `Plugin::PRESETS` lists `Preset { name, values }`,
  sets of parameter values; a parameter a preset does not name goes to its
  default. `apply_preset`, `current_preset` and `validate_presets` do the
  work, from any thread and without allocating, and the plugin hears of a
  load as parameter events in its next block. CLAP offers a preset-discovery
  factory and `preset-load`, VST 3 a program list (`IUnitInfo`) and a
  program-change parameter (choosing the program loaded last again loads
  nothing, so a host that sends every value again does not undo a person's
  edits), an Audio Unit `FactoryPresets` and an
  applying `PresentPreset`, LV2 a `presets.ttl` in the bundle with a value
  for every control port, the standalone runner and `Harness`
  `presets`, `load_preset` and `current_preset`. A plugin whose presets
  name a missing parameter is not created. Mangue Pluck ships four.
  **Breaking:** `manguebyte_lv2::BundleFiles::files()` returns a `Vec`
  instead of an array, and `BundleFiles` has two new fields,
  `presets_file` and `presets`.
- One frame's events have an order (ADR 0032, item 27): parameter values
  first, then the rest, each in the order added. The VST 3 wrapper always
  did it; `Harness` now does too, whatever order a test schedules in, and
  CLAP keeps the host's. The VST 3 wrapper calls `Plugin::reset` on
  `setProcessing(false)`, as `Harness::reset` and CLAP's `deactivate` do.
- Note-end events (ADR 0035): `Plugin::NOTE_ENDS` and
  `OutputBuffer::note_end` let a plugin tell its host when the voice of a
  note has finished sounding. The CLAP wrapper sends `CLAP_EVENT_NOTE_END`
  with the note's identifier, channel and key, as its input port's note
  (no output note port is declared for it, and a plugin that only ends notes
  sends nothing else); the other formats have no equivalent and send
  nothing. For a polyphonic instrument, `manguebyte_dsp::Synth::drain_ended`
  returns the notes whose voices ran out of release, were taken over, were
  slurred away from or were stopped at once (a choke, all sound off, a
  budget), and the notes that got no voice (a key the tuning leaves
  unmapped), without allocating; a note struck again after its voice ran
  out in the same block is not ended. Mangue Pluck sends them. **Breaking:**
  `OutputKind` has a new variant, `NoteEnd`, so an exhaustive `match` on it
  needs an arm.
- The host's threads for a render pool (ADR 0036, item 107):
  `Plugin::host_threads` returns a `HostThreads` link, and the CLAP wrapper
  offers `clap.thread-pool` for it: the plugin's `exec` runs the helper of
  its `RenderPool` on a thread the host lends, and
  `pool.run_with(count, |n| threads.request(n))` asks the host for them,
  falling back to the pool's own workers when the host has none.

### Interface

- The piano keyboard plays a plugin's voices from its editor, and lights the
  notes the audio thread plays (ADR 0031, issue #7).
  `manguebyte_midi::keyboard::PlayedKeys` holds the keys played on screen in
  one atomic word each (velocity, held, a count of strikes): the editor
  presses and releases them, and the audio thread reads what changed since
  its last block as note messages with `PlayedKeys::read` and a `HeardKeys`
  of its own, wait-free, without allocating, with one atomic load when
  nothing changed. It is a state, not a queue, so nothing fills up while the
  plugin is not processing and a key let go always ends with a note-off; a
  tap shorter than a block is heard whole. `PianoKeyboard::play_into` plays
  into it, and `PianoKeyboard::light_from` lights the keys a
  `manguebyte_midi::keyboard::KeyboardState` says are sounding, read once per
  frame and drawn again only when they change. Mangue Pluck's editor has a
  three-octave keyboard (`EDITOR_KEYS`, and `EDITOR_SIZE` is now 520 by 260)
  that plays its synth through `Event::from_midi`, the path the host's notes
  take, and lights the host's notes and its own; with the keyboard untouched
  its output is the same, sample for sample, as without an editor.
  `KeySpan::new` is now `const`. Tested headless at scales 1 to 2, with the
  audio side under the allocation guard (`crates/manguebyte-ui/tests/keyboard.rs`,
  `realtime.rs`, `crates/manguebyte-midi/tests/realtime.rs`,
  `plugins/pluck/tests/editor.rs`); not yet played by hand in a host
  ([TECH_DEBT](docs/TECH_DEBT.md) item 131).
- Child windows on macOS (ADR 0028, part 2): `Window::open` in
  `manguebyte-window` takes a `Cocoa` parent and puts an `NSView` of its own
  at its top-left corner, with the same handler, events and presenting as on
  Win32: damage, the back buffer given to the view's layer, resizes by either
  side, pointer buttons, moves and click counts, wheel turns in lines, keys,
  typed text through `NSTextInputClient`, focus, the text caret's place for
  input methods, timers and the backing scale factor. A key or wheel turn the
  handler does not use, and a mouse button past the middle one, goes on up
  the responder chain. The view's class is named after the binary, so two
  plugins in one process do not share it.
  Not on macOS yet: application windows, the clipboard, file dialogs and
  drops (editors in hosts are below). The
  `Window probe (macOS)` CI job tests it on real views, by drawing them into
  bitmaps and sending them events (`crates/manguebyte-window/tests/macos.rs`),
  at the runner's backing scale factor of 1 and in a test window that says its
  factor is 2; no Retina display has run it. New dependencies, on macOS only:
  `objc2-app-kit`, `objc2-quartz-core`, `objc2-core-graphics` and, through it,
  `objc2-io-surface`.

### Instruments and the processor budget

The framework's own instruments can spend a `core::governor` budget (ADR
0018). Nothing changes for one that is not asked to: `process_with` renders
as before. From a fresh start, and as long as no voice has been thinned, a
budget that covers every voice, or an offline block, gives that output bit
for bit. After a budget has thinned voices, they come back over 6 ms rather
than at once (under `process_with` too), and the output may differ from that
of a run no budget touched.

- `Synth::process_budgeted` renders within an `Allowance`, and
  `Synth::process_governed` inside a `Governor`. Held, then louder, then
  newer voices come first; each gets the best of its tiers that fits. A
  voice with no room fades out over 6 ms, then waits to be faded back in if
  it can, and is stolen if not; a new note with no room is silent.
  `demoted_voices` and `suspended_voices` count them.
- `Voice` has six new methods, all with defaults (one tier of one unit,
  stolen when cut): `tier_count`, `tier_cost`, `set_tier`, `audibility`,
  `can_suspend` and `skip_suspended`.
- `OrganVoice` renders at three tiers: whole; without leakage and click
  noise; with only its three loudest drawbars besides. A held key waits.
- `PartialBank::set_partial_limit` drops partials in groups of 16, fading
  them out and back, and renders none of the groups that have gone; its
  output still does not depend on how blocks are cut.
- `Sampler::process_budgeted` and `process_governed` demote voices from the
  sinc to the cubic interpolator, crossing over 6 ms; suspend held loops and
  steal the rest. `SamplerVoice` has the two tiers inside a `Synth`.
- `ProcessContext::offline`: set by the CLAP wrapper (the `clap.render`
  extension, which it now offers), the VST 3 wrapper (offline process
  mode), the standalone runner's `Engine::set_offline` and the plugin
  `Harness`, which renders offline unless `Harness::set_offline(false)`. The
  instruments render everything in such a block, so a plugin that passes
  them its context need do nothing. The Audio Unit and LV2 wrappers do not
  set it yet.
- `core::governor`: `Governor::govern`, `allowance` and `discard_block`,
  `Allowance::absorb`, and `RenderPool::run_governed`, which gives the
  pool's report to the governor.
- A block in which a budget cuts voices spends more than it, by what their
  fades cost.

### Core

- `simd`: a SIMD register type for processors to vectorise their own loops
  with (ADR 0029). A loop is a `Kernel`, generic over the instruction set
  `Isa`; `simd::dispatch` and `Backend::dispatch` run it compiled for
  `Backend`'s SSE2, AVX, AVX2, NEON, WebAssembly SIMD or scalar code,
  without `unsafe` in the caller. A `Register` is 256 bits on every backend
  (8 `f32` or 4 `f64`): the four operations, `add_product` (a product then
  a sum, never fused), `sqrt`, `abs`, negation, `min`, `max` and `clamp`
  (defined as `a < b ? a : b`, so a NaN clamps to the low bound),
  comparisons giving a `Mask` that combines and selects, unaligned,
  `Aligned` and partial loads and stores, `splat`, and reductions across the
  lanes in a fixed order. Nothing allocates. The tests compare every
  operation, on every backend of the machine, with plain Rust bit for bit
  (any NaN standing for any other where arithmetic made it), over every pair
  of a set of special values and thousands of random registers, and a
  recursive loop likewise; CI runs them on x86-64 and AArch64, and in
  WebAssembly with `simd128` through the `simd_register_wasm` example.
  While subnormals are flushed (`NoDenormals`), `min`, `max` and what is
  built on them may give a subnormal operand back as zero on some backends,
  which the tests allow for there and nowhere else. `run`
  must be marked `#[inline(always)]`, or on AVX it may run many times
  slower.
- `lookup`: lookup tables, built off the audio thread and read without
  allocating. `LookupTable` reads at a fractional index, `LookupTransform`
  a function over a range of inputs, linearly or with a four-point Lagrange
  cubic, sample by sample or a block in place; `SineTable` reads a period at
  any phase. `LookupTransform::tanh` and `exp` are ready made, from the
  crate's own functions. Every input reads a finite value (outside the
  range, an end; NaN, the start), and the same bits on every system, which
  a fingerprint checks. Largest errors: the sine with 2 048 points within
  `1.3e-6` linearly (for phases from -2 to 2 turns), and within `2.5e-7`
  (`f32`) or `2.1e-12` (`f64`) with the cubic; `tanh` with 4 096 points
  within `3.4e-6` linearly, and within `3.0e-7` (`f32`) or `1.2e-10`
  (`f64`) with the cubic. The `f32` figures were checked at every input in
  range by a test run by name; the tests CI runs sweep the range and try
  the worst inputs it found. The documented bounds
  (`h^2 / 8`, `3 h^4 / 128` and, at a table's ends, `h^4 / 24` times the
  derivative) are checked on a sine at four spacings.
- `manguebyte` re-exports both.

### Windows on Linux

- X11 child windows in `manguebyte-window`
  ([ADR 0028](docs/adr/0028-macos-and-x11-windows.md), part 1). On Linux,
  `Window::open_with_context`, new, makes a window inside a host's X window
  and drives it from the host's loop: the connection's descriptor
  (`EditorContext::watch_fd`), or a 16 ms timer where the host watches none,
  and the host's timers for the window's. It has no thread of its own and
  refuses to open where the host offers neither. It speaks the protocol
  through `x11rb` in pure Rust (neither `libX11` nor `libxcb`), presents with
  `PutImage`, answers exposes from its back buffer, reports the pointer, the
  wheel, keys with the text they type and the keyboard's focus, takes its
  scale from `Xft.dpi`, and sends keys and wheel notches the handler does not
  use on to the parent. A key held when its release may go elsewhere (the
  keyboard moving or being grabbed by another client) is reported released.
  Tested against `Xvfb` in the `Window probe (X11)` job.
- Application windows on X11 (part 4). `App::new` now works on Linux, on the
  X server `DISPLAY` names (it was `WindowError::Unsupported`), and
  `App::open_window` makes top-level windows with a title, size limits and a
  close request the application answers (`WM_DELETE_WINDOW`), which keep
  their logical size when `Xft.dpi` changes. `App::run` waits with `poll` for
  the server and for the timers of the windows and of the application, with
  no thread and no static. Application windows have the clipboard
  (`CLIPBOARD`, large text in pieces both ways) and take files and text
  dragged from other programs (XDND). `Window::set_icon`, new, gives one an
  icon (`_NET_WM_ICON`), at most `MAX_ICON_SIDE` on a side; on Win32 it
  answers `WindowError::Unavailable`. The interface glue's
  `open_app_window` and `Editor::open_in_app` open on them, so a standalone
  program shows its interface on Linux. Tested against `Xvfb`, with no
  window manager, in the `Window probe (X11)` job; what the test plays (the
  window manager, other programs' clipboard and drags) has not been tried
  with real ones.
- On Linux child windows, the ones plugin editors are in, have no
  clipboard, drops or file dialogs ([TECH_DEBT](docs/TECH_DEBT.md) items 124,
  127 and 128).
- File dialogs on Linux
  ([ADR 0030](docs/adr/0030-file-dialogs-on-linux.md), ADR 0028 part 6):
  `open_files`, `pick_folder` and `save_file` of an application window ask
  the XDG desktop portal (`org.freedesktop.portal.FileChooser`) over the
  session bus, so the dialog is the desktop's own (GTK, GNOME, KDE) and
  works from a sandbox. With filters (written to match whatever the case of
  the letters), the starting folder, the name to save as, the title and
  `x11:<xid>` as the parent. The call is modal as Win32's is: it runs the
  application's loop until the person answers, so timers and other windows
  go on, and the window takes no pointer input meanwhile; closing the
  window or asking the application to quit closes the dialog (one the
  portal has not named yet is closed when it does, by the application's
  loop; the end of `App::run` waits 5 s at most for that). Escape and
  closing the dialog are a cancel. The portal is spoken to by a small D-Bus
  client of the crate's own (the alternatives, among them `zbus`, are in the
  ADR): no new dependency, no thread, no static. Where there is no session
  bus, no portal or no file chooser behind it, the call fails with the new
  `WindowError::DialogService`, saying which. A window inside a host's
  window answers `Unavailable`: it cannot wait without stopping the host.
  Tested against a scripted bus and against a private `dbus-daemon` with a
  fake portal (the `Window probe (X11)` job, which fails if the daemon is
  missing), and the real portal's dialogs were driven once by hand on Xfce
  (`xdg-desktop-portal-gtk`) with `examples/dialogs.rs`; no CI test clicks a
  real desktop's dialog.
- `WindowError` has three new variants, `NoHostLoop`, `Unavailable` and
  `DialogService`.

### Plugin editors in hosts on Linux

- The editors of plugins made with the framework open inside a host's X11
  window, in CLAP (`gui` with `CLAP_WINDOW_API_X11`) and in VST 3
  (`IPlugView` with `kPlatformTypeX11EmbedWindowID`), as they do inside a
  Win32 window on Windows ([ADR 0028](docs/adr/0028-macos-and-x11-windows.md),
  part 3, Linux half). `manguebyte_gui::Editor` now supports `WindowApi::X11`
  on Linux and opens its window with `Window::open_with_context`, so the
  editor runs from the host's loop (CLAP `timer-support` and
  `posix-fd-support`, VST 3 `IRunLoop` queried from the `IPlugFrame`) and
  never from a thread of its own. Nothing was needed in the two wrappers
  themselves: they already offered the loop to the editor contract.
- An editor refuses a host that gives it no loop: `set_parent` (CLAP) and
  `attached` (VST 3) answer failure, with nothing left registered, where the
  host offers neither timers nor descriptors, and also where it offers
  descriptors but no timers, since frames could not run (`EditorError::NoHostLoop`
  and `EditorError::Platform`).
- `manguebyte-host` opens hosted CLAP and VST 3 editors in X11 windows. It
  already kept the editor's timers (`pump`, `next_editor_timer`) and listed its
  descriptors (`editor_fds`, `editor_fd_ready`) for the application's loop;
  that is now tested through a real plugin.
- Tested on every pull request under `Xvfb`, in the `Window probe (X11)`
  job: the example plugins' libraries, hosted through CLAP and through VST 3,
  open their editors in a window of the test's, whose pixels read back from
  the server are, for Mangue Duck, exactly what the same editor draws without
  a window; a drag injected with XTEST reaches the host as a gesture and the
  hosted processor (Mangue Pluck's audio half reports it, Mangue Duck ducks by
  the new depth); an editor opens at a new scale, closes and opens twenty
  times leaving no window, descriptor or timer; the editor of a dropped plugin
  and of a parent window destroyed under it go cleanly; and two plugin
  binaries in one process draw and edit on their own. **Not tried:** no
  third-party host (no DAW was available), no window manager, no XEmbed, and
  no desktop's X server or XWayland; see [TECH_DEBT](docs/TECH_DEBT.md) items
  95 and 124.

### Plugin editors in hosts on macOS

- The editors of plugins made with the framework open inside a host's
  `NSView`, in CLAP (`gui` with `CLAP_WINDOW_API_COCOA`) and in VST 3
  (`IPlugView` with `kPlatformTypeNSView`), as they do in Win32 and X11
  windows ([ADR 0028](docs/adr/0028-macos-and-x11-windows.md), part 3, macOS
  half). `manguebyte_gui::Editor` now supports `WindowApi::Cocoa` on macOS.
  Its view runs on the host's main thread and run loop, with timers of its
  own; nothing was needed in the two wrappers, which already passed the view
  on and kept sizes in points.
- An editor in a view counts its size in points, as CLAP and VST 3 do there:
  the host sees the editor's logical size, the view is that many points and
  as many more device pixels as the backing scale factor says, and a new
  backing scale factor changes the picture, not the size. A scale given by
  the host is refused (`OpenEditor::set_scale` answers false); the wrappers
  already refused it before it reached the editor.
- `manguebyte-host` opens hosted CLAP and VST 3 editors in an application's
  `NSView` through the same `open_editor`, `set_editor_size`,
  `set_editor_scale`, `close_editor` and `pump` as elsewhere; nothing in its
  API changed.
- `manguebyte_window::macos::testing::Host` reads the views inside its view
  that another binary made (`child_frames`, `child_is_hidden`,
  `child_pixels`) and sends them the primary button through the window
  (`child_mouse`), for tests of hosted editors.
- Tested on every pull request on CI's macOS runner, in the `Test (macos-latest)`
  and `Window probe (macOS)` jobs (`crates/manguebyte-host/tests/macos_editors.rs`):
  the example plugins' libraries, hosted through CLAP and through VST 3, open
  their editors at the top-left corner of a window's view, at their size in
  points; the view drawn into a bitmap is, for Mangue Duck, exactly what the
  same editor draws without a window, at the runner's backing scale factor of
  1 and in a window that says its factor is 2, where the view is twice as
  many device pixels; a drag sent through the window reaches the host as a
  gesture and the hosted processor, at both factors; a scale from the host
  and another size for these fixed editors change nothing; an editor closes
  and opens twenty times leaving no view or timer; the editor of a dropped
  plugin and of a parent view destroyed under it go cleanly; and two plugin
  binaries in one process draw and edit on their own. **Not tried:** no
  Retina display, no change of the backing scale factor while an editor is
  open, no resizable editor, no third-party host or DAW; see
  [TECH_DEBT](docs/TECH_DEBT.md) items 95, 125 and 130.

### Devices

- WASAPI's exclusive mode, as a host of its own: `"WASAPI exclusive"`
  (`manguebyte_devices::WASAPI_EXCLUSIVE`) follows WASAPI in
  `audio_hosts` on Windows, with the same devices by the same
  identifiers, so a saved setup moves between the two by its `host` line.
  A device serves this program alone, without the Windows mixer, on a
  period down to its shortest (3 ms on the development machine's Realtek
  output, where shared mode adds about 10 ms of its own; output ran in #50
  and has not been re-run since #55); the buffer sizes offered start there.
  Drivers that refuse it, Windows' Bluetooth audio among them, are reported,
  not worked around.
- Input and duplex in that host: an input alone, or an input and an output
  on one callback, each device on its own stream and thread, joined by the
  bridge that `DuplexStream` uses, which follows the drift between the two
  clocks. An input that will not open leaves the output running
  (`Fallback::InputDropped`). The host describes a device by the channel
  counts and rates it takes exclusively, and a channel count the settings
  do not name is one it takes. `AudioHost::exclusive_support` lists each
  device with what it takes, or why it cannot be held (`ExclusiveRefusal`).
  The callback is told no latencies. A saved setup that names this host and
  an input now takes that input exclusively: before, the host had no inputs.
  Tested in CI with stand-ins for the devices; capture and duplex have not
  yet run on a real device (TECH_DEBT item 123).
- `manguebyte-wasapi`, a new crate: the COM calls behind that host, which
  `manguebyte-devices` cannot make since it forbids `unsafe`. `start` plays
  an output and `start_capture` records an input, once a period. A period the
  driver has no buffer for (`AUDCLNT_E_BUFFER_ERROR`) is passed over, an
  input being handed silence marked as a discontinuity; a stream stops after
  about a second of them, or when its callback panics
  (`Error::CallbackPanicked`), and says so.

### Browser engine (`manguebyte-web`)

- Eight more effects in a part's chain, codes 15 to 22 (chain bits 15 to 22):
  the formant filter (`formant.*`), the tape with wow and flutter
  (`tape.*`), the ring modulator (`ringmod.*`), the frequency shifter
  (`freqshift.*`), the transient shaper (`transient.*`), the three-band
  compressor (`multiband.*`), the stereo widener with bass mono
  (`widener.*`) and the granular delay (`granular.*`), the processors of
  `manguebyte-dsp` of those names, each with its parameters, its curve for an
  editor (three new kinds: `frequency_map`, `gain_envelope`, `width_curve`)
  and its place in the chain's order. Measured through the engine
  (`tests/effects_added.rs`): the ring modulator's sum and difference
  tones, the frequency shifter's one sideband, the transient shaper's
  gains, the compressor's band, the widener's mid and side, the tape's
  harmonics and delay, the formant filter's response against its curve,
  and the output in every quantum with the settings moving. The tape delays its part (411 frames at 48 kHz,
  `Engine::part_latency_frames`, `partLatency`), and the others are not
  delayed to match. The auto-pan, bitcrusher and tremolo were already
  parts of the chain and stay the engine's own. There is no vocoder stage:
  a chain has one signal. `Chain` has eight more fields and `Effect::ALL`
  eight more entries, a change for Rust code that spells out every field.
- **A change of behaviour:** `'all'` for a part's chain (`CHAIN.all`,
  `Chain::ALL`) now includes the eight new stages, so its number is
  different (bits 15 to 22 are set too) and a part made with it allocates
  their memory, the granular delay's and the tape's lines most of all. They
  start switched off and change nothing until switched on; `CHAIN.all_0_2`
  is the thirteen it was.
- A part plays in a tuning: `Engine::set_tuning`, `tune::decode`, the export
  `mb_set_tuning` and `engine.setTuning(part, tuning)` in JavaScript, for
  equal divisions of any period, the named temperaments, Scala `.scl` and
  `.kbm` text and MTS messages, on the synth, every instrument of
  `manguebyte-dsp` but the drums and the samplers; measured on each kind
  (`tests/tuning.rs`). A session that sets none renders as it did.
- Controllers for sampler parts: record kind 7
  (`EventRecord::controller`, `engine.setController`) sets controller 0 to
  511 to a value from 0 to 1, which the SFZ instrument's `<opcode>_onccN`
  modulations and region filters read, and does what MIDI says for the
  pedal and the channel mode messages (`tests/controllers.rs`).
- The interface is still version 2 and has a revision, 1
  (`ffi::ABI_REVISION`, `mb_abi_revision`, `engine.revision`, the bridge's
  query 7): an older engine refuses the new chain bits and ignores the new
  record kind, and `js/bridge.js` falls back to the thirteen effects of
  0.2.0 for `'all'`. The sessions of 0.2.0 render the same bits
  (`tests/compat.rs`, on x86-64 Linux).
- The Aratu Bridge plugin carries all three: message 0x14 sets a tuning
  and query 7 gives the revision (`docs/ARATU_BRIDGE.md`); controller
  records and the new chain bits needed nothing new, and
  `plugins/aratu-bridge/tests/same_bits.rs` plays them all over a socket
  and compares them, bit for bit, with the engine.

### Fixed

- A VST 3 plugin made with the framework answers a block with no audio and
  no running component, which only carries parameter changes (what
  pluginval's validator calls "Parameters Flush 2": `setupProcessing`, then
  `process` with zero samples and no buses), with `kResultOk`, and keeps the
  changes. It answered `kResultFalse`, which pluginval reported as "The
  component failed to process without audio buffers!" for all three example
  plugins on every system.
- A NaN delay time no longer reaches a delay line's buffer index
  arithmetic (issue [#23](https://github.com/alessonqueirozdev-hub/manguebyte/issues/23),
  TECH_DEBT 29). `DelayLine::read` and the `Delay` setters clamped with
  `f64::clamp`, which passes a NaN through; they now use the same rule as
  `read_nearest` and `read_cubic`. A NaN delay reads the most recent
  sample, `Delay::set_time` takes a NaN as the shortest time,
  `set_feedback` as no feedback and `set_mix` as all dry, so a NaN from a
  modulator or a host parameter can no longer make every later output NaN.

### Parameters and state

- A choice saves the name of its option, not its index (TECH_DEBT item 14):
  `Param::saved_name` and `Param::restore_name`, `ParamState::get_name`,
  `set_name` and `names`, and `LoadReport::unmatched`. State with a name
  has the header `manguebyte-params 2`; state without one is still written
  as version 1. State saved with an index loads as before. An option that
  was removed or renamed leaves the parameter as it was and is listed as
  unmatched, and options with one name are saved by index.
- The CLAP and VST 3 wrappers and `Harness::automate` drop a host's NaN
  parameter value, and the CLAP wrapper a NaN or infinite modulation
  amount, as the AU and LV2 wrappers did; an infinite position still acts as
  the range's nearer end (TECH_DEBT item 55).
- The allocation guard covers `ParamSmoother`, the change detector and the
  reads and writes of every parameter type
  (`crates/manguebyte-params/tests/realtime.rs`, TECH_DEBT item 3).

### Checks in CI

- Fuzz targets for every parser of bytes someone else made (`fuzz/`,
  TECH_DEBT item 2): audio files, peak caches, MIDI files and streams,
  SFZ, state documents, saved parameter state, OSC and LV2 Turtle. A CI job
  fuzzes each for 30 s from a seeded, cached corpus; another replays the
  seeds and every input that once failed on stable. Its first find: a saved
  document could name a node id or a next id at the end of `u64`, and the
  next edit overflowed (in a build without overflow checks it wrapped round
  to the root's id). Such ids are now renumbered and the next id brought
  down to a limit when a document is loaded.
- Benchmarks in CI (item 4): `cargo run --release -p manguebyte --example
  perf --no-default-features --features sampler` times filters, the FFT,
  convolution, an oversampler, a reverb, sampler voices and a graph against
  `benchmarks/baseline.json`; the `perf` job fails at 1.5 times a baseline
  and keeps its numbers as an artifact.
- `cargo deny` also checks security advisories (item 5), on every change
  and every week.

## [0.2.0] - 2026-11-12

The second release on crates.io: 27 crates, two of them new,
`manguebyte-state` (application state with undo and redo) and
`manguebyte-ump-io` (the systems' own MIDI 2.0 output, for
`manguebyte-devices`). Before 1.0 a minor version may break the API:
Breaking, below, lists what code written against 0.1.0 may need.

### Core

- `pool`: rendering independent jobs (voices, divisions, chains of
  effects) on several cores inside one audio callback, with output bit for
  bit that of one thread (ADR 0015). `RenderPool` owns a fixed set of
  `Job`s and a fixed number of workers started with it; `run` renders the
  first `count` jobs on the workers and the calling thread, taken from an
  atomic counter, and `rendered` gives them back in index order to mix.
  The audio thread renders any job no thread has begun and spins, for at
  most the pool's wait limit, only for jobs a worker is rendering; a job a
  late worker still holds is dropped from that block, counted in
  `BlockReport` and `PoolStats`, and not lent out by `job_mut` until it is
  done. Nothing allocates or locks on the audio thread; parked workers are
  woken with `Thread::unpark`. Workers ask for real-time scheduling
  (MMCSS "Pro Audio" on Windows, `SCHED_FIFO` elsewhere) and report what
  they got; `Promotion` does the same for any thread. A pool of zero
  workers renders on the calling thread. `run_with` and `Helper` let a
  host's threads do the work, as CLAP's `thread-pool` extension would.
  Tested: bit identity over 1 to 8 threads, five block sizes and random
  job sets; a worker stalled for 400 ms costs the audio thread the 2 ms
  limit; no heap use under the counting allocator; workers ended on drop;
  an idle pool of seven workers used no measurable processor time over a
  second. `examples/pool_speed.rs`, on an Intel Core i3-1215U busy with
  other builds, 64 voices of 32 partials in blocks of 128 frames at
  48 kHz: 6.47 ms a block on one thread, 3.55 ms on two (1.83 times
  faster), 1.64 ms on four (3.94), no gain from eight; a parked worker
  starts about 20 to 30 µs after `run` begins (TECH_DEBT item 107).
- `governor`: keeps an instrument inside the block's deadline by giving it
  a budget to spend (ADR 0018). `Governor` measures each block's rendering
  time against its deadline (frames over the sample rate; two reads of the
  monotonic clock a block, through `Instant`) and gives a budget for the
  next block in abstract cost units, which the instrument spends in its
  own order of priority: demote voices, drop partials, steal voices. The
  instrument states relative costs; the governor learns the load of one
  unit, with a fast attack (half the way a block, all of it above the
  ceiling, at most twice the estimate a block), a slow release, a 5 %
  hysteresis, and a recovery of at most a doubling every half second; it
  settles at the target (70 % unless set) less the hysteresis.
  `spike_blocks(n)` makes a rise count only once it has lasted `n`
  blocks. Offline it gives the maximum budget and never reads the clock;
  `set_quality_floor` and `set_max_budget` bound it; `note_missed` counts
  missed jobs as a full deadline's load, and `note_report` takes a render
  pool's `BlockReport`. `Allowance`
  spends a budget tier by tier and says whether the instrument was
  limited. Nothing allocates or locks. Tested on a fake clock: a step to
  twice what fits brought under the target within three blocks and kept
  there, a rise between target and ceiling answered within four, a slow
  ramp never more than 1 % over the target, recovery monotonic and never
  faster than the doubling rate whatever the block size, a lone 56 ms
  preemption halving the budget at most (ignored with `spike_blocks(3)`),
  a budget below the cheapest voice recovering, noise inside the band
  moving nothing and larger noise within stated bounds, offline, floor,
  maximum, missed jobs; no heap use under the counting allocator.
  `manguebyte-dsp`'s `examples/governor_organ.rs` plays a `PartialBank`
  organ asked for twice what fits, on the real clock: on the development
  laptop, busy with other programs, on a real-time thread, the load's
  99th percentile held at 70 to 71 % (the target) with no block late (all
  of them without the governor), 13 to 17 % of the organ rendered; at
  normal priority 0.3 to 0.7 % late and 0.3 to 10 % rendered, and with
  `spike_blocks(3)` 6 to 39 % late and 7 to 18 % rendered (TECH_DEBT item
  111).
- `vector`: SIMD-accelerated operations on slices of samples (issue #10).
  `scale`, `copy_scaled`, `add`, `add_scaled`, `multiply`, `scale_ramp`,
  `peak`, `dot`, `sum_of_squares`, `complex_multiply_add`,
  `interleave_stereo`, `deinterleave_stereo`, and the conversions
  `i16_le_to_f32`, `i24_le_to_f32`, `i32_le_to_f32`, `f32_to_i16_le` and
  `f32_to_i24_le`, for any `Sample` (`f32` and `f64` on the vector units).
  `Backend` names the instruction sets (`Scalar`, `Sse2`, `Avx`, `Avx2`,
  `Neon`, `Simd128`), runs any one of them, and `Backend::detect` picks
  the fastest the processor has: asked once with `cpuid`, no system call,
  and kept in an atomic. WebAssembly uses SIMD when built with `simd128`.
  Nothing allocates, the crate still has no dependencies, and Miri runs the
  scalar code. The element-wise operations and the conversions give the
  scalar loop's results bit for bit on every backend (a product then a sum,
  no fused multiply-add); the tests compare every backend with the scalar
  definitions over lengths from 0 to 4 099 and every alignment, all 65 536
  16-bit values and the 24-bit ones. Sums add in one fixed order, the same
  on every processor: 16 running sums for `f32` (8 for `f64`) added in
  pairs, then what is left over. `examples/vector_speed.rs` times them. On
  an Intel Core i3-1215U, against the loops they replace, in blocks of 512
  (AVX2): `peak` 11 to 13 times faster, `sum_of_squares` 6.5 to 7.2,
  `scale_ramp` 3.3 (`f64`) to 6.6 (`f32`), stereo interleaving 3.5 to 6,
  `f32_to_i16_le` 4.6, `i24_le_to_f32` 4.9, `i32_le_to_f32` 5.5,
  `complex_multiply_add` 1.7 to 2.4, `dot` 1.5 to 2.2 and gain and mixing
  1.4 to 2.3 (the compiler already vectorised those with SSE2); dot
  products shorter than about a hundred elements are slower than the old
  four-sum loop (TECH_DEBT item 92).
- `AudioBuffer`'s `apply_gain`, `apply_gain_ramp`, `mix_from`, `peak`,
  `rms` and its interleaving copies of one and two channels run on them.
- `module::file` names the file of the binary the code is linked into,
  a plugin's own library in a plugin, by asking the system about an
  address inside it: `GetModuleHandleExW` with
  `GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS` and `GetModuleFileNameW` on
  Windows, `dladdr` elsewhere, `None` under Miri and on WebAssembly
  (ADR 0012).
- `vector::add_partials` renders a bank of sine partials, given as the
  slices of a `Partials` (phasor, rotation, gain and its step, left and
  right gains), into a stereo pair: each frame a partial's gain moves,
  `gain * sin` is sent to both sides, and its phasor turns, Caecilia's
  order. The vector backends give each partial a lane and interleave the
  registers of a group of 16, so the rotation that waits on the one
  before it no longer sets the speed. Every partial's samples, phasor and
  gain are those of the plain loop bit for bit on every backend, and a
  frame's samples are added in a fixed order (16 running sums, pairs,
  then the rest), so the output is the same on every backend too; against
  adding the partials one after another it differs only by the rounding
  of the sums, within `2 (n + 5) 2^-24` of the sum of the terms'
  magnitudes. Tested against the definition over 0 to 257 partials and 0
  to 200 frames, and against the plain loop.
- `vector::add_scaled_ramp` (a gain ramp mixed into a bus) and
  `vector::add_product` (a block mixed in under a gain that changes every
  frame, such as an envelope): element-wise, bit for bit on every backend.

### DSP

- `PartialBank` can sound blown rather than computed (ADR 0026), without
  touching what its gains, rotations and ramps mean. `set_air` puts
  narrow-band noise of a set depth and bandwidth around a partial, its
  phasor multiplied by `1 + depth · n(t)`; `start_attack` gives a partial a
  `PartialAttack`: a delay, a rise, an overshoot that settles, a breath of
  extra air that starts wide and narrows, and a pitch that settles;
  `restart_attack` does so from the level a sounding partial has now;
  `set_wind_jitter` wanders the bank's gain and every partial's frequency
  by one ratio, on top of whatever a bellows model sets, so that harmonics
  stay harmonic. They update every 32 frames, in straight lines between, on
  a new kernel, `vector::add_modulated_partials`. `PipeVoicing::FLUE_PRINCIPAL`
  is a documented starting point, most of it a judgement, heard by no one on
  a real organ yet. A bank that asks for none of it runs the old kernel, and
  renders the same bits as before, checked against fingerprints taken from
  the code before the change. With it, the output is the same bit for bit
  whatever the blocks and on every backend run (scalar, SSE2, AVX and AVX2 on
  one x86-64 machine; NEON and WebAssembly SIMD have not been run). Measured
  on the output
  (`tests/partial_voicing.rs`): the skirt's level within 0.5 dB and half its
  peak within 20 % of half the bandwidth, up to 375 Hz at 48 kHz, falling at
  6 dB an octave, with the first image of the updates over 55 dB under its
  peak; the partial's own line within 0.02 dB under a skirt of -20 dB; an
  attack at every frame within a stated bound of its smoothsteps, 0.0005 of
  the full level for a rise of 1 440 frames and 0.023 for one of 256; upper
  partials half way up first, within 32 frames of when they are asked to be;
  the jitter's depth in cents and in decibels within 10 %, and the partials
  under it in the same ratio within 0.002 cents; and a change of depth or
  width while playing no larger a step from sample to sample than 1.3 times
  the noise's own. 2 000 partials at 48 kHz in blocks of 128 frames,
  against the plain kernel, on one logical processor of a Core i3-1215U
  (`examples/partial_voicing_speed.rs`): air 1.4 to 1.6 times (0.05 to 0.11 of
  a core on AVX2), air and jitter 1.6 to 2.1 (0.07 to 0.13), all three with
  every partial always in an attack 1.8 to 2.5 (0.08 to 0.15). `examples/organ_pipe_wavs.rs` writes a
  pipe and a chord, plain and voiced, to compare by ear (TECH_DEBT item 119).
- The space around an organ's pipes (`manguebyte_dsp::space`, ADR 0025),
  for an organ that renders each pipe as its own mono signal. Geometry in
  metres: `Position`, `Speakers` (one azimuth per channel, up to 16;
  pairwise equal-power panning with the sine law, stereo at ±30°), and a
  `Listener` whose `place` gives a `Placement`: pan, delay (distance over
  343 m/s), distance gain (`reference / r`, held near the listener) and
  air absorption as a one-pole whose cutoff falls with distance, matched
  below it to a loss growing with the square of the frequency (0.077 dB/m
  at 8 kHz, about ISO 9613-1's at 20 °C and 70 %; an approximation, not
  the standard). `Chest` lays a rank out: chromatic, C and C♯ sides with
  the largest pipes outside or in the middle, mitre, and heights that
  follow the pipes' lengths. `Windchest` places thousands of pipes into
  one accumulation ring per output channel: a sounding pipe's block goes
  through its air filter and four Lagrange taps (or linear, or none),
  then is written ahead at its delay with each channel's gain, as
  fixed-point integers so that the output is the same bit for bit
  whatever the block size and whatever order the pipes are added in; a
  pipe holds four numbers of state and costs nothing while silent. Moving
  a sounding pipe crossfades over 20 ms. `Reflections` computes a
  rectangular room's image sources (Allen and Berkley, 1979) up to order
  6, with absorption and an optional one-pole per wall, panned from each
  image's direction; `EarlyReflections` plays them from a division's
  mono bus into the output channels, gathered in a fixed order, and
  crossfades to a new set. `keep_tail` takes the first part off an
  impulse response for the `Convolution` tail. `SwellBox` is a
  `Processor` for an enclosed division: an opening from 0 to 1 sets a
  level linear in decibels (−30 dB closed) and a one-pole cutoff linear in
  octaves (1 kHz to 20 kHz), both smoothed sample by sample over 50 ms.
  Tested (`tests/space.rs`): the power of the pan within 1e-14 of one all
  round for stereo, 5 and 8 channels; a pipe on the left louder on the
  left, the two channels' power the same within 1e-4 across ±60°; a
  pulse arriving at `d / 343` s within 1e-3 of a sample (measured 1.2e-4)
  from 1.3 m to 40 m; the high-frequency cost of each interpolation at the
  worst fraction as documented (cubic: 1.1 dB at 12 kHz, 3.3 dB at 16 kHz,
  8.4 dB at 20 kHz of 48); the air's loss at 10 kHz as the law says to
  1e-4 from 2 m to 80 m; the windchest, the reflections and the swell box
  bit for bit the same over block sizes from 1 to 512, with pipes
  starting, stopping and moving and a set of reflections changed; the
  windchest's pipes added in reverse order giving the same bits; a moving
  pipe and a new set of reflections stepping no more than the steeper of
  the two steady signals and what the 20 ms fade adds, a tenth of the jump
  without it; first-order reflections' images, delays, gains and pans as
  computed independently, within 1e-12; the lattice's `4k² + 2` paths of
  each order; the swell box's level at 200 Hz within 0.25 dB of the law
  and its loss at 8 kHz growing as it closes; sweeping and slamming the
  pedal never stepping more than the glide's slope, where no glide jumps
  by 0.9; no heap use under the counting allocator. Measured
  (`examples/space_speed.rs`, a busy Intel Core i3-1215U): 300 sounding
  pipes of 2 000 into stereo, 128 frames at 48 kHz, 0.22 to 0.28 ms a
  block (8 to 11 % of its time), about three times that while all of them
  crossfade; reflections of order 3 about 0.04 ms, of order 6 0.21 to
  0.25 ms; the swell box under 0.01 ms. Limits: TECH_DEBT 118.
- `TableShape::cycle` and `TableShape::frames`: the poly synth's
  wavetables as cycles to draw, one at any position or all
  `TableShape::FRAMES` frames, read from the richest level as a low note
  plays them. They share the tables the voices use, built once; for an
  interface thread, not the audio one. Tested against what the voice
  reads, sample for sample.
- Tuning (`manguebyte_dsp::tuning`): a `Tuning` gives each of the 128
  keys a frequency, and fractional keys one between, interpolated in
  pitch; built off the audio thread from `TuningSettings` and never
  changed after. A key's frequency is a table lookup, a fractional note's
  one interpolation and one `exp2`. It owns no heap memory, so it is sent
  through `manguebyte_core::spsc` and dropped on the audio thread for
  free. Scales (`Scale`): equal divisions of the octave or of any period
  (12, 19, 24, 31, 53, Bohlen-Pierce's 13 to the tritave); twelve-note
  `Temperament`s on any key, built from their definitions in fractions of
  the Pythagorean or syntonic comma (Pythagorean, quarter-comma meantone,
  Werckmeister III, Kirnberger III, Vallotti, Young's second, five-limit
  just intonation) or from a table of cents or of deviations from equal
  temperament; Scala files, `ScalaScale` (`.scl`: comments, ratios, cents,
  negative cents, any period) and `KeyboardMapping` (`.kbm`: patterns,
  unmapped keys, the range to retune, reference key and frequency, formal
  octave), with the line of every error. On top: any reference key and
  frequency, a transposition in keys, a detune in cents and a `Stretch`
  (cents per octave below and above a pivot, the straight-line model
  Caecilia 1.x used). `MtsMessage` reads the MIDI Tuning Standard's bulk
  tuning dump (checksum checked) and single note tuning changes (real
  time, and with a bank), and applies them without allocating;
  `mts_pitch_bytes` writes a pitch in its three bytes. `Tuning::default()`
  is 12-tone equal temperament with A4 at 440 Hz and gives
  `440 · 2^((note − 69) / 12)` bit for bit for every note, whole or not.
  The tests check every temperament against its published cents to half
  a thousandth of a cent in every octave and on every key, Caecilia 1.x's
  twelve reference tables (six temperaments at 440 and 415 Hz, 128 keys)
  within 1e-9 cent (the largest difference is 3.5e-12), equal divisions
  to 1e-13, Scala files of every kind through to the table, error lines,
  MIDI tuning messages to their resolution, and fractional notes rising
  without a jump through eight tunings.
- `Synth::set_tuning` gives every voice a tuning through the new
  `Voice::set_tuning` (a default method that ignores it), real-time safe;
  a note on a key the tuning leaves unmapped does not start. Every pitched
  instrument plays in it: plucked strings, FM, the organ, the acid and
  kick basses, the polysynth, bowed strings, winds, mallets and the choir
  take their key's pitch from the tuning and add bends, glides and their
  own transpositions on top in semitones, as MIDI Tuning Standard synths
  do. Measured: each moves by what the tuning moves its key by, within
  1.5 cents, at A4 = 415 Hz, in 19-tone equal temperament and in meantone.
  With the default tuning, given or not, each renders what it rendered
  before bit for bit, and a tuning swapped while notes play allocates
  nothing (`tests/tuning.rs`). Limits: TECH_DEBT 108.
- `PartialBank` and `Partial`: a bank of sine partials for additive
  voices, such as Caecilia's organ pipes. `new(max)` allocates once;
  `set(i, Partial { freq_hz, gain, pan })`, `set_frequency`,
  `set_rotation` (increments the caller already has: two stores, no sine
  or cosine), `set_gain`, `ramp_to(i, target, frames)` (Caecilia's step,
  added before each sample), `set_pan` (equal power) and `set_pan_gains`,
  `set_phase` and `set_phasor`; `render_add(&mut left, &mut right)` adds
  the partials in use on `vector::add_partials`, split only where a ramp
  ends, so the output does not depend on the caller's block sizes. Every
  64 frames rendered each phasor gets Caecilia's Newton step back to the
  unit circle, which keeps its magnitude within 3e-5 of 1 for as long as
  the bank runs; measured over ten minutes at 48 kHz, 2.8e-6. Sixteen
  partials from 0 Hz to Nyquist keep their frequency over ten seconds
  within 1e-4 Hz (5e-8 relative above 20 Hz). The tests check every
  backend against the scalar code bit for bit with settings changed every
  64 frames and blocks of 1 to 4 096 frames, every phasor and gain
  against Caecilia's kernel bit for bit, the mix against it within the
  stated bound, and that rendering does not allocate.
  `tests/partial_bank_cost.rs` (ignored) measures Caecilia's tutti, 3 000
  partials with new rotations and ramps every 64 frames. On an Intel Core
  i3-1215U under load, as one bank, against Caecilia's scalar kernel (1.0
  of a core, 3 000 partials per core): SSE2 4.2 times faster, AVX 5.6,
  AVX2 6.4 to 7.7 (about 19 000 partials per core); as 200 banks of 15,
  Caecilia's voices: SSE2 3.2, AVX 4.1, AVX2 4.2 (12 900 per core).

- `ConvolutionEngine` and `FirFilter` run on `manguebyte_core::vector`.
  The direct head works across the frames of a piece of the block, a
  scaled copy of the input per tap, in groups of 32 taps; the products of
  spectra are `complex_multiply_add`, and spectra are kept as interleaved
  real and imaginary parts for it. Ten seconds of stereo through a
  two-second response at partition 256 (`examples/convolution_speed.rs`):
  1.25 times faster in `f32` and 1.5 in `f64`; a 63-tap direct FIR is as
  fast as before in `f32` and 1.1 times faster in `f64`. The output is
  still the same however the audio is cut into blocks.
- `Bitcrusher`: bit depth as a continuous value (a step of `2^(1 - bits)`),
  optional triangular dither, and sample-rate reduction by a zero-order
  hold of any factor from 1 to 64, whole or not, with an optional
  eighth-order elliptic anti-aliasing low-pass. Measured: every output is a
  whole number of steps within half a step of its input; the noise of
  rounding a sine matches `step² / 12` to 0.25 dB (0.5 dB at 6 bits) and
  dithered `step² / 4`; dither carries a tone of 0.3 steps through at its
  level to 5%; with anti-aliasing, a 10 kHz tone held at a quarter of
  48 kHz folds back more than 85 dB quieter than without.
- `Tremolo` and `AutoPan`: a level, or a position between left and right,
  moved by an `Lfo` of any shape, at a rate in hertz or locked to the
  tempo from the `Transport` in `process_with` (a cycle every so many
  quarter notes, starting on beat zero), with a stereo phase offset per
  channel for the tremolo, the `MixLaw` and `PanMode` of a `Panner` for the
  auto-pan, and optional smoothing that takes the click out of square and
  sawtooth shapes. Measured: the gain follows `1 - depth * (1 - v) / 2` on
  every sample, the depth read on a tone is the depth set, a synced cycle
  lands on the beat whatever the block size, and the equal-power auto-pan
  keeps the power of the two sides. `Lfo::phase` and `Lfo::shape` read the
  LFO's place in its cycle and its shape.
- `RingModulator`: the input multiplied by a cosine carrier of a frequency
  in hertz, with a stereo phase offset, or by the sidechain of
  `process_with` (`RingCarrier`), with a mix. Measured by FFT: a tone comes
  out at exactly the sum and the difference of the two frequencies, each
  at half its level, and every other bin, the tone's and the carrier's
  among them, is empty to within 1e-9.
- `FrequencyShifter`: every partial moved by the same number of hertz, up
  or down, by the single-sideband method of the Bode shifter, with
  feedback and a mix; `process_sample` gives both sidebands. The 90-degree
  network is a pair of all-pass chains, the branches of an elliptic
  half-band filter (Valenzuela and Constantinides) moved up by a quarter
  of the sample rate, with as many sections as it takes to hold the image
  90 dB down from 20 Hz to as far below half the sample rate: 16 at
  44.1 and 48 kHz, 18 at 96 kHz, 20 at 192 kHz, and no latency. Measured
  from the coefficients on a fine grid, and by FFT on tones shifted up,
  down and through 0 Hz: the shifted tone at its own level to 1e-4, the
  image more than 90 dB down, nothing else above 1e-7.
- `StereoWidener`: the side of a stereo signal scaled by a width from 0
  (mono) to 2, the mid never touched, with optional bass mono that keeps
  only the side above a cutoff (a fourth-order Linkwitz-Riley split of the
  side). Measured: at a width of 1 the output null-tests against the input
  sample for sample; the mono sum `L + R` is unchanged to 1e-14 at every
  width, with bass mono on or off; the side below the cutoff follows the
  crossover's high band to 0.05 dB (24.6 dB down an octave below it).
- `TransientShaper`: the attack and the sustain of each note raised or
  lowered, independently of its level, from an `EnvelopeFollower` of the
  peak level and two followers of that envelope, one slow to rise and one
  slow to fall; a gain is applied in proportion to how far the envelope is
  from its follower, all of it from 12 dB. Measured: the first millisecond
  of a hit out of silence moves by the attack gain to 0.1 dB, at levels
  from 0 to -40 dB and gains from -12 to +12 dB; the tail from 150 to
  300 ms by the sustain gain to 0.05 dB; steady tones at 100 Hz and 1 kHz
  stay within 1 dB of their level with both gains at +12 dB.
- `MultibandCompressor`: three bands from a fourth-order Linkwitz-Riley
  `Crossover`, a `Compressor` of its own on each (`band_mut`), added back
  up. Measured: while no band compresses, the output is flat to 1e-7 dB at
  every frequency, for three pairs of crossover frequencies; a full-scale
  60 Hz tone is turned down by the low band alone, by the 15 dB its
  compressor settles at, while a 10 kHz tone 40 dB down beside it moves
  by less than 0.05 dB.
- `TapeSaturation`: a first-order pre-emphasis shelf, an asymmetric `tanh`
  curve of the crate's own (the middle moved off zero, the gain scaled back
  by the slope at zero so quiet signals keep their level) run four times
  oversampled, the exact inverse shelf, a DC blocker, and wow and flutter
  from a delay line read at a moving position, with drift that makes the
  wow's rate and depth wander along a seeded random path; a mix with the
  dry signal delayed to line up, and a fixed reported latency. Measured:
  wow of 10 cents and flutter of 4 cents move a tone's pitch, tracked by
  its zero crossings, up by the depth to 0.1 cent and down by the same
  ratio; drift repeats from its seed and stays within a quarter more depth
  at a quarter more rate; a quiet tone passes within 0.01 dB; a symmetric
  curve makes no second harmonic (below -100 dB) and an asymmetric one
  does; up to 20 kHz the oversampling holds what folds back more than
  100 dB down, where the same curve at the sample rate leaves it less than
  40 dB down; the impulse arrives at the reported latency.
- `Vocoder`: a channel vocoder of 8 to 32 bands spaced evenly in pitch,
  each a fourth-order state-variable band-pass on the modulator (the
  sidechain of `process_with`, or the input itself) and on the carrier
  (the input), the carrier's bands weighted by the modulator's levels from
  an `EnvelopeFollower`, with formant shift of up to an octave either way,
  gain and mix. Measured: a band reads a sine at its centre at its
  amplitude to 5%, two bands away more than 20 dB down; with 8, 16 and 32
  bands, two carrier tones come out at the carrier's amplitude times the
  modulator's to 0.5 dB, 12 dB apart as the modulator's were; the output
  follows a modulator that moves between bands; an octave of formant
  shift opens the carrier an octave up and leaves the original place more
  than 20 dB down; a silent modulator silences the carrier.
- `GranularDelay`: Hann-windowed grains of the delayed signal, started on
  a steady clock (density), each from a position plus a random spray, at
  its own pitch (a set pitch plus a random pitch spray), placed at random
  across the stereo field, with feedback through a `tanh` and a mix. The
  grains live in a pool of 64 fixed when the delay is made; nothing is
  allocated after `prepare`, also at the densest settings with the pool
  full. Measured: at an overlap of two with nothing random the output is
  the input delayed by the position to 1e-12; grains an octave up or 19
  semitones down put the cloud's peak at the shifted pitch; spray keeps
  every echo within the position and the spray; a fixed seed repeats the
  render exactly for any block size, and another seed differs.
- `FormantFilter`: the first three formants of a vowel as parallel
  state-variable band-pass resonances, morphing A, E, I, O, U evenly in
  pitch, with a shift of up to an octave, gain and mix. The formant
  frequencies are Peterson and Barney's (1952) averages for men; the
  bandwidths and levels are the crate's own. Measured on the impulse
  response: every formant of every vowel is a peak within 1% of the table
  (4% where two formants lie within an octave), at its level to 1.5 dB;
  the morph and the shift put the formants where they say.

### Formats

- `opus`: an Ogg Opus encoder of the CELT layer, written from RFC 6716 and
  RFC 7845 (issue #2). `opus::write`, `opus::write_file`,
  `AudioWriter::opus` and `AudioWriter::create_opus` write a constant
  (`OpusOptions::constant`) or variable (`OpusOptions::variable`) bitrate
  of 6 to 510 kbit/s a channel, in frames of 2.5 to 20 ms
  (`FrameDuration`), with the comments and pictures of a `Metadata`
  (`OpusOptions::with_metadata`) in `OpusTags`. One or two channels go
  into one stream, three to eight into the coupled pairs of the Vorbis
  layouts (mapping family 1), more into a stream each (family 255). Audio
  at another rate is taken to 48 kHz with a copy of `manguebyte-dsp`'s
  resampler, and the identification header records its rate. The
  pre-skip and the granule position of the last page make every stream
  decode to exactly the frames written (at 48 kHz), and the bytes are the
  same however the audio is cut into calls. On the crate's stereo test
  signal the noise lies 1.4, 8.7 and 15.7 dB under the masking threshold
  of the tests' model at 64, 128 and 256 kbit/s. SILK and hybrid frames
  are not written; see TECH_DEBT item 89.
- WAV reading and writing convert samples with `manguebyte_core::vector`,
  a run of samples at a time instead of one call per sample, and stereo is
  split from and into interleaved frames with it; the bytes and samples are
  the same as before. Ten seconds at 48 kHz in memory
  (`examples/pcm_speed.rs`), mono and stereo: 16-bit written 3.2 to 7 times
  faster, 24-bit and float 1.7 to 2.7; read in blocks of 512 frames 6 to
  16 times faster, whole 1.1 to 1.8; six channels 1.2 to 2.5 times
  faster, except whole float files, about as fast as before (0.9).
- The CELT bit allocation, band shapes and pulse coding of the Opus
  decoder are shared with the encoder, through a range encoder (RFC 6716,
  section 5.1) in place of the decoder: the decoder decodes as before, bit
  for bit.
- The Ogg page writer of the Vorbis encoder moved to the `ogg` module,
  shared with the Opus encoder; Vorbis files are unchanged.

### Signal processing

- Overlap-add resynthesis for spectral processing, in
  `manguebyte_dsp::stft` (issue #13). `Stft` takes a frame of
  `fft_size` samples every `hop`, applies the analysis window, runs the
  real FFT, hands the spectrum to a `SpectralProcessor` (a trait, or a
  closure through `Stft::from_fn`), transforms back, applies the
  synthesis window and overlap-adds. Any transform size from 1 to 65 536
  and any hop up to it are accepted, with any `Window` or its square root
  (`StftWindow::SquareRoot`) on either side, as long as the two windows
  overlap-add to a constant at that hop: `Stft::new` computes the sum
  and refuses the rest with `StftError::NotOverlapAdd`, which says by how
  much the sum strays. The synthesis window is divided by the sum, so an
  unchanged spectrum gives back the input exactly (within 1e-13 in double
  precision) after the latency, which is `fft_size - 1` less the
  synthesis window's leading zeros and reported by `latency_samples`.
  Frames fall at fixed points of the stream, so the output is the same bit
  for bit however the host cuts its blocks. Mono and any number of
  channels; nothing is allocated after `prepare`.
- Three effects built on it: `SpectralGate`, a gate per bin with a
  common threshold, thresholds of each bin's own, a floor and a learned
  noise profile, which makes it a simple denoiser (22 dB less white noise
  in the tests, a tone about 30 dB above it kept within 0.02 %);
  `SpectralFreeze`, which holds the magnitudes of a frame and keeps each
  bin's phase turning at its measured rate; and `PitchShift`, a basic
  phase-vocoder pitch shifter that moves each spectral peak with its
  region, after Laroche and Dolson (1999). See TECH_DEBT item 94 for what
  they leave over.

### Graph

- The engine mixes the inputs of a bus and its delay lines with
  `manguebyte_core::vector::add`, a run of frames at a time; the sums are
  the same, bit for bit. The browser engine of `manguebyte-web` adds its
  parts and a steady reverb send the same way.
- Sidechains, events and feedback are routed through `manguebyte-graph`
  (issue #9). Every change is additive; nothing in 0.1.0 was removed or
  changed its signature.
  - **Buses and channels.** Every node has a main input and a sidechain
    (`Bus`), which it receives as `ProcessContext::sidechain`, as a plugin
    receives its second bus. `connect_sidechain` feeds the sidechain, and
    `connect_with` takes a `Route`: the bus, a range of channels from the
    source into a range of the target, and an optional delay.
    `Graph::SIDECHAIN` is the sidechain the engine itself is given, as a
    source. A node with nothing routed to its sidechain receives the
    engine's own, as before. A `Compressor` keyed by another node sounds
    bit for bit as one keyed directly, in five block patterns, and so does
    Mangue Duck hosted as a CLAP and keyed through a graph
    (`manguebyte-host/tests/clap_duck.rs`).
  - **Events.** `connect_events` sends one node's events to another, from
    `Graph::INPUT` (the engine's events) and to `Graph::OUTPUT`
    (`GraphEngine::output_events`). `add_with_events` adds a node that
    sends events, with a closure that collects them after each block, for
    an arpeggiator of one's own or a hosted plugin's `output_events`.
    Events arrive on their frames, held back with the audio when latency
    compensation delays a path; on a shared frame they are merged in a
    fixed order (the engine's first, then by node in the order the nodes
    were added), whatever the block sizes and the order of connecting. A
    node with no event connection receives the engine's events, as
    before. Each input holds `EVENT_CAPACITY` (1,024) events a block;
    `GraphEngine::lost_events` counts what did not fit.
  - **Feedback.** `connect_feedback(from, to, frames)`, or a `Route` with
    a delay, is the only connection that may close a loop, a node's loop
    onto itself included; any other loop is refused with
    `GraphError::Cycle`, whose message now says that feedback needs a
    delay. The delay is in frames, not blocks, so a loop does not change
    with the block size: a delay of at least the largest block is free,
    and a shorter one, down to one frame, makes the engine run the graph in
    pieces no longer than it. A comb filter built this way matches the
    recursion computed frame by frame, bit for bit, with delays of 1, 3, 8
    and 13 frames in five block patterns.
  - **Latency compensation** now also lines up sidechains and events with
    the main inputs, and events with the graph's output. Feedback
    connections are not compensated: they delay by exactly what they say.
  - **Live edits.** A new plan takes over, from the plan it replaces, the
    contents of every delay both have (feedback, compensation, events held
    back), with a swap of vectors on the audio thread. An edit elsewhere in
    the graph is no longer heard on a compensated path or in a loop. The
    engine stays free of allocation, locks and frees while it processes
    and while it applies edits, which the allocation guard in
    `tests/graph.rs` checks for a graph that uses all of the above.
  - A node with a single input receives it copied rather than summed into
    silence, so a negative zero keeps its sign and a hosted plugin in a
    graph sounds bit for bit as it does alone.
  - Limits: TECH_DEBT 88.

### Sampler

- `Sampler::set_tuning` and `SamplerVoice` through `Synth::set_tuning`:
  a key's pitch in the tuning takes the place of the key number in a
  region's pitch, the note offset, `tune`, `transpose` and the wheel
  staying intervals on top; notes on unmapped keys do not start. Every key
  from 45 to 93 measured within 0.05 cent of Werckmeister III at
  A4 = 415 Hz with a stretch; the default tuning renders bit for bit what
  the sampler rendered before; changing tunings while playing allocates
  nothing.
- Filters per region in `manguebyte-sampler`: `cutoff` turns on a filter
  of the region's `fil_type`, among `lpf_1p`, `hpf_1p`, `lpf_2p` (the
  default), `hpf_2p`, `bpf_2p`, `brf_2p` (and their `_sv` spellings),
  `lpf_4p`, `hpf_4p`, `lpf_6p` and `hpf_6p` (`FilterType`): bilinear
  Butterworth responses built from trapezoidal state-variable sections,
  whose `resonance` raises the gain at the cutoff by its decibels. Other
  types are reported and the region plays unfiltered. `fil_keytrack`,
  `fil_keycenter` and `fil_veltrack` move the cutoff in cents, and so does
  the filter envelope (`fileg_delay` to `fileg_release`, `fileg_vel2*`,
  `fileg_depth`, `fileg_vel2depth`). The cutoff is worked out every 16
  frames and glides in between, is held below 0.49 of the sample rate, and
  nothing is allocated. The tests measure each low-pass and high-pass
  type against its Butterworth response within 0.05 dB through the
  sampler, the band types at and away from their centre, -3 dB at the
  cutoff, the resonance's peak, keytrack and veltrack within half a cent,
  and the filter envelope over time.
- Modulation by controllers: `<opcode>_onccN` (also `_ccN`, and SFZ 1's
  `ampeg_attackccN` form) for `amplitude`, `volume`/`gain`, `pan`,
  `tune`/`pitch`, `cutoff`, `resonance`, `fileg_depth` and every stage of
  `ampeg_*` and `fileg_*`, several on one opcode adding up, with
  controllers 0 to 511 (`MAX_CONTROLLERS`). Envelope stages read their
  times and levels when they start, as SFZ players do; the rest follows
  the controller while the note plays. `set_ccN` and `set_hdccN` give the
  initial values (`Control::set_cc`, `Instrument::controller_default`),
  and `label_ccN` is kept (`Control::label_cc`). MIDI control changes
  reach controllers 0 to 119; `Sampler::set_controller(controller, value,
  frame)` sets any of them from a plugin's parameter on its frame within
  the next block, without a MIDI message, so parameters bound above 127
  never collide with a musician's controllers; `Sampler::controller`
  reads one back. Every change glides over 10 ms
  (`CONTROLLER_SMOOTHING_SECONDS`). Reset all controllers (121) restores
  the MIDI controllers RP-015 resets, and a new instrument's initial values
  apply to the controllers no one has set. `tests/controllers.rs` measures
  each modulation on a playing note, the steps a jump leaves, the reach of
  MIDI messages and the independence from block sizes; `tests/realtime.rs`
  runs filters, modulations and `set_controller` under the counting
  allocator. Limits: TECH_DEBT 101.
- Streaming from disk (ADR 0014): `Instrument::open_streaming` and
  `load_streaming` keep in memory only the head of each WAV, AIFF or FLAC
  sample (`StreamOptions::preload_frames`, 65 536 frames by default, from
  the earliest `offset` that plays it) and its loops, and read the rest
  while a note plays, on reader threads (`reader_threads`, a start hook
  for their priority), into a lock-free ring per voice (`voices`,
  `ring_frames`). The audio thread never waits, locks or allocates: a
  voice asks for its frames as it starts, and one whose frames have not
  arrived holds its last value and fades out over 6 ms, counted by
  `Instrument::stream_underruns`. `ram_budget` bounds the memory of
  heads, loops and whole samples, shortening every head alike when it has
  to. `wait_for_streams` lets an offline render wait for the disk. The
  same layer serves other players: `SampleStore::open` and `open_keeping`
  give a `StreamCursor` per voice, whose `read` returns
  `CursorRead::Frames` or `CursorRead::Underrun` and whose `seek` back
  into a loop kept in memory costs nothing. `tests/streaming.rs` plays a
  set of 16- and 24-bit WAV and stereo FLAC files, with pitch, offsets, a
  sustain loop past the head and a release trigger, bit for bit as from
  memory at three block sizes and one to three readers; streams 256 voices
  at once, bit for bit; shows a reader slowed on purpose counted as
  underruns with no step between frames larger than the sine's own;
  checks a store's cursors, its budget and the readers stopping on drop;
  and reports memory per mode. `tests/realtime.rs` runs streaming voices
  and cursors under the counting allocator. Limits: TECH_DEBT 106.
- Lossless compression in memory: `StreamOptions::compress` packs what
  stays in memory (heads, loops, samples kept whole; with
  `preload_frames(usize::MAX)`, whole samples and no streaming) in
  independent blocks of 1024 frames: a block of 16- or 24-bit values is
  the residual of the best of five fixed predictors in Rice codes, any
  other block its `f32` bits. A voice unpacks the blocks it reaches, and
  the next one ahead, into its slot (four blocks each), on the audio
  thread, without allocating. Measured on ten seconds of a decaying
  six-harmonic tone with noise: 7.6 bits a sample at 16 bits (4.2 times
  smaller than `f32`, 2.1 times smaller than the file) and 15.6 at 24
  bits (2.1 and 1.5 times), unpacked in 128 and 158 ns a frame in an
  unoptimised build. The output is the same bits as from memory unpacked
  (`tests/streaming.rs`, streamed and packed at two block sizes, and
  whole and packed); 24 four-second 16-bit pipes with two-second loops
  take 18.4 MB whole, 10.8 MB streamed and 2.7 MB streamed and packed.
- Releases chosen by how long the note was held, for organs: SFZ has no
  opcode for it (`lotimer`/`hitimer` count from the last sample of a
  group, and ARIA does not play them), so `mangue_loheld` and
  `mangue_hiheld` give a release-triggered region a range of seconds held.
  `mangue_release_crossfade` starts a release with an equal-power
  crossfade from the note's sustaining loop, which takes back its own
  release and stops when the crossfade ends, and `mangue_release_align`
  starts the release, within that many frames after its `offset`, where
  its next 128 frames best match the sustain's (normalised
  cross-correlation, bounded work on the audio thread, no allocation),
  with the sustain's fraction of a frame. `tests/held_release.rs`: the
  release follows the time held; a sine sustain into a sine release at
  eight random loop positions keeps its phase within 0.01 rad (measured
  0.0000) and steps no more than two sines in phase can, where without
  alignment the phase jumps by up to 2.2 rad; with no sustain to cross
  from, the release starts at full level. `tests/blocks.rs` and
  `tests/realtime.rs` play them too. Both `Sampler` and `SamplerVoice`.
- Pitch and level from a model outside the sampler, for Caecilia's wind:
  `Sampler::modulate_key(key, pitch_ratio, gain)` and `modulate_all`, which
  the next block reaches along a straight line, frame by frame, and
  `SamplerVoice::modulate(pitch_ratio, gain, frames)`. The ratio scales the
  step the voice reads at through the same interpolator; a voice with no
  modulation reads as before, bit for bit. `SincReader` is that
  interpolator on its own, public, with a ratio for every output frame
  (`process(input, ratios, output)`), and the voices find their taps with
  the same function. `tests/modulation.rs`: a 2-cent, 5 Hz frequency
  modulation of a 1 kHz sample measures 1.9996 cents through the sampler
  and 1.9999 through `SincReader` (bound 0.01), within 1.9e-5 of the
  ideal waveform (bound 1e-4); a gain ramps over one block and other keys
  are left alone; `SamplerVoice` takes the same; `SincReader` gives the
  same bits in pieces of any size. `tests/realtime.rs` runs all three
  under the counting allocator.

### Fixed

- A MIDI input port closed or unplugged while a note was held under a
  device manager, as a standalone plugin's are, sent no note-off, so the
  plugin never released the voice and it could sustain for ever; the same
  went for a held sustain pedal. The place where the ports meet the queue
  to the audio thread now follows each port's notes and pedals, with the
  tracker of the MIDI output port (ADR 0023), and a port closed by
  `disable_midi_input`, `Standalone::set_midi_input`, `apply`, `follow` or
  `Standalone::poll_devices` gives the plugin a note-off of velocity zero
  for every note it holds and then a controller 64 of zero for every
  channel it holds a pedal down on, once. Nothing changes on the audio
  thread: they reach it through the same wait-free queue. What
  a port and another hold together is no longer one port's to end, which
  also changes what a plugin hears from two ports in play: a note or pedal
  two ports hold ends when the last lets go, and a key struck again while
  held, by any port, is a note-off and a note-on on one frame, so every
  note-on has one note-off. A note-off for a note the port does not hold is
  dropped, and one that finds the queue full waits for room. Controllers
  120, 121 and 123 to 127 pass as they are, and a note or pedal they ended
  still gets its note-off or lift from its port, since only the plugin knows
  whether it took them up. A velocity prefix (controller 88) now waits, per
  port and channel, and reaches the plugin right before its note. Limits are
  in `manguebyte_devices::midi` and TECH_DEBT item 120. Tested on the
  headless backend, with no heap use on the audio path or the delivering
  thread.
- `Synth` ignored controllers 124 to 127, though MIDI makes each of them
  include all notes off, as `manguebyte_midi`'s trackers read them, and
  `NoteInput` forgot the notes on an MPE zone's master channel when it read
  one: the note-off that followed went out with no identifier, on the member
  channel, and missed the voice, which then sounded for ever. They now
  release the channel as controller 123 does.

- Tests that write files under `CARGO_TARGET_TMPDIR` used fixed folder
  names, so two runs of them sharing a target directory (parallel agents,
  two CI-like runs) deleted or overwrote each other's LV2 bundles, scan
  fakes and library copies: a host LV2 test could fail building its
  bundle and pass alone. `manguebyte-host`'s tests get a `Scratch` folder
  named with the process id and a number of its own, removed when
  dropped, and the other crates' tests that did this name their folders
  with the process id and remove them at the end.

- `cargo mangue` built the programs that write an LV2 bundle's Turtle files
  and an Audio Unit's `Info.plist` in the workspace's target directory,
  where cargo could give their builds of the plugin and of the framework the
  same file names as the workspace's own: after a bundle was made in
  release, `cargo test --release` could fail with "multiple different
  versions of crate `manguebyte_plugin`". They are now built in
  `target/manguebyte/helpers`.
- A block longer than a graph was prepared for was run in pieces with all
  of its events given to the first piece, at offsets past that piece's
  end, so they took effect at the end of the first piece instead of on
  their frames; the later pieces were also given the context's offset
  unchanged, which misaligned a sidechain. Each piece now gets the events
  that fall in it, on their frames, and an offset that says where it
  begins.
- `RenderPool` is no longer `Sync`: `job` and `rendered` lend jobs by `&self`
  and a job need not be `Sync`, so two threads could race on one through safe
  code. A wait limit too long to add to the clock, such as `Duration::MAX`,
  panicked on the audio thread; it now waits without a limit.
- `RenderPool::job` and `job_mut` could return `None` after a block with no
  miss, for a job nothing was rendering: a worker waking after the block
  closed took the job's flag, then saw the block was closed, and held it for
  that moment, or longer if the system stopped it there. A caller that
  changes its voices between blocks had a job refused for no reason, and a
  pool test failed in CI that way. Each job now has one atomic claim word
  (ADR 0015, note of 2026-11-02): a thread that comes late fails a
  compare-and-swap and writes nothing, so `None` now means a job a block
  counted missed, or one a block abandoned by a panic. The same moment could make a later block count a job
  missed for nothing, which is gone too. A panic in a job or a `request` on
  the audio thread now closes the block as it passes, where it used to leave
  jobs lendable and claimable at once. Tested in the module's tests with no
  thread and no timing (`a_thread_that_comes_late_changes_nothing`, a word
  from an earlier block, a held job, a job let go during a block or as it
  closes, both panics) and under load
  (`every_job_is_lent_after_a_block_that_missed_none`).
### Application state

- `manguebyte-state`, a new crate for what an editor edits, undoes, saves
  and hands to the audio thread: the part of JUCE's
  `juce_data_structures` a plugin with a real editor needs, designed in
  ADR 0008. A `Document` is a tree of typed nodes (numbers, text,
  switches, bytes, references to parameters and to other nodes) with ids
  that never change and are never reused. Every change is a named
  transaction through `Document::edit`, taken back whole if it fails, and
  undone and redone as one; `begin_gesture` and `end_gesture` make a knob
  drag one step, `edit_merging` merges a series by key, a new step
  discards the redo branch, and `HistoryLimits` bound the history by steps
  and bytes. There are no listeners: readers drain a change journal with
  cursors of their own (`Document::changes`), or poll a `VersionWatch`
  from another thread. `Document::link_params` mirrors a plugin's
  parameters on a node: `Tx::set_param` is an undoable step that writes
  the atomic, `sync_params` copies host automation in without touching
  the history. A versioned text form (`to_text`) and a compact binary one
  (`to_bytes`) load tolerantly, reporting what they skipped, and
  `Migrations` bring an application's older schemas up to date.
  `Settings` keeps keys and values in the user's configuration folder.
  `snapshot::channel` hands snapshots built from a document to the audio
  thread, which never allocates, frees or locks to read them (tested
  under the counting allocator). Random edit sequences, gestures, series
  and failed edits are undone back to every earlier tree and checked
  exactly. Limits: TECH_DEBT 87.
- `manguebyte-params`: `ExtraState`, state a `ParamSet` keeps beside its
  values, such as a document. `param_set!` lists such fields after
  `extra`; `ParamSet::save_extra` and `load_extra` reach them, and
  default to nothing.
- `manguebyte-plugin`: `save_state` writes a parameter set's extra state
  after the values, as named sections, in plugin state version 2;
  `load_state` reads versions 1 and 2. State without extra state is
  version 1, exactly as before. `manguebyte_state::SharedDocument` is
  such state, so a plugin's saved state, in every format, carries its
  document.
### Transport and timeline

- A tempo map, a transport clock and timeline primitives, in
  `manguebyte_dsp::timeline` (issue #8). `TempoMap` holds tempo points,
  each a step or a linear ramp to the next, and time signatures on bar
  lines, and converts between frames, seconds, quarter notes (PPQ
  positions) and bars, beats and ticks, in closed form both ways. A ramp
  is linear in time, as CLAP's `tempo_inc` describes one, so the tempo
  squared is linear in beats and every conversion is an algebraic formula
  that stays exact as a ramp flattens; the type's documentation derives
  them. A position lands on the first frame at or after it, and a frame's
  tempo and bar follow the same rule, so where a change lands and what a
  frame reports always agree. `TempoMap::from_midi_file` reads a Standard
  MIDI File's tempo and time signatures, and gives the same times as
  `MidiFile::tick_to_seconds`.
- `TransportClock` plays a map block by block: play, stop, seeking by
  frame or beat, a loop in beats or frames, a new map or sample rate that
  keeps the musical position. Each `ClockBlock` gives the `Transport` for
  the block, the `Piece`s it is cut into where the loop goes round (as
  many times as a short loop needs), and, as a `BlockTimeline` with its
  map, the beat, tempo and bar of every frame, the frames any beat lands
  on and the tempo points and time signatures inside the block. The
  position is a whole frame and everything musical is worked out from it,
  so the positions are bit for bit the same over six block patterns, at
  44.1, 48 and 96 kHz, through a ramp, two time signatures and a loop.
  `ClockControl` works a clock from another thread: commands and new maps
  go through the wait-free queue, the replaced map comes back to be freed
  there, and the position, tempo and state are published as atomics.
  Advancing the clock is under the allocation guard
  (`crates/manguebyte-dsp/tests/realtime.rs`).
- `ProcessContext::timeline` (`with_timeline`) hands a processor the map
  and the block's place on it when the transport comes from a clock.
- `Harness` plays a tempo map: `with_tempo_map`, `set_tempo_map`,
  `tempo_map`, `transport_clock`, `play`, `stop`, `set_recording`,
  `seek_beat`, `seek_frame` and `set_loop_beats`, so a test automates
  tempo and meter and checks what the plugin did with them. The plugin
  sees the map in its context.
- The standalone runner has a real transport: `Standalone::transport`
  gives a `ClockControl` (play, stop, seek, loop, a new tempo map while it
  plays), and `Engine::with_transport_clock` and `Engine::transport_clock`
  put a clock of the caller's in the engine.
- The CLAP wrapper reads the host's position in seconds, bar number and
  tempo increment, and the LV2 wrapper `time:bar`. The CLAP host sends
  them on when the transport knows them.
- Limits: TECH_DEBT 86.

### Plugins

- **Auxiliary output buses** ([ADR 0017](docs/adr/0017-auxiliary-output-buses.md)).
  A plugin lists output buses besides its main one in
  `Plugin::AUX_OUTPUTS` (`AuxOutput`: a name, a channel count, on or off
  by default), such as an organ's divisions or a drum machine's pads, and
  writes them from `Plugin::process_with_aux`, whose default calls
  `process_with_output` and leaves them silent. `AuxOutputs` holds the
  buses of one block, readied without allocating: a bus the host
  switched off is not given to the plugin, so it costs nothing, and the
  host gets silence from it. `AudioBuffer::narrow` and `widen` cut every
  bus with a block processed in pieces.
  - CLAP: an audio port per bus after the main output, with its name,
    width and port type; `audio-ports-activation` switches them, every
    port starting on, as CLAP says.
  - VST 3: an auxiliary audio output bus each, `kDefaultActive` as
    declared, switched by `activateBus`, arranged at its one width.
  - Audio Units: an output element each, named, of fixed width; the
    plugin runs once per slice whichever element a host pulls first, and
    every element is rendered, since a unit cannot switch one off.
  - LV2: an optional audio output port per channel after the main
    outputs, grouped per bus with the port-groups extension (stereo and
    mono groups with their designations); a bus whose ports are all
    unconnected is off.
  - Standalone: each bus mixed into device channels of its own, by
    default the ones after the main output's, for the buses on by
    default; `Engine::with_aux_channels` and
    `StandaloneOptions::aux_channels` move them or leave them unheard.
  - The harness: `set_aux_active` switches a bus between renders, and
    `aux_output` gives what the last render wrote on it.
  - `plugins/divisions`, Mangue Divisions: an example organ whose Great,
    Swell, Choir and Pedal, each played from a MIDI channel of its own,
    go out on four stereo buses and together on the main output. CI runs
    clap-validator, Steinberg's validator, lilv and auval on it.

- **Parameter names that change at run time** ([ADR 0020](docs/adr/0020-parameter-names-at-run-time.md)),
  for a plugin whose parameters stand for different things at different
  times, such as an organ whose numbered stops drive whichever organ is
  loaded. `ParamInfo::set_display_name`, `set_short_name` and
  `set_display_unit` work from any thread but the audio thread; the id
  and `ParamId` never change. `display_name`, `short_name` and
  `display_unit` read the current labels (`Param::display_name` too),
  while `name` and `unit` keep what the parameter was made with.
  `with_short_name` gives a short name from the start. The labels sit
  behind a lock taken off the audio thread only; `labels_version`, on
  `ParamInfo` and summed on `ParamSet`, counts changes in an atomic and is
  what the wrappers poll, so a batch of renames is one notice to the host.
  `ParamDescription` and the text of values (`display_plain`,
  `parse_display`) follow the current name and unit.
  - CLAP: `get_info` gives the current name. The audio side notices a new
    count before each block and in `flush` and asks for `on_main_thread`,
    which calls `rescan(CLAP_PARAM_RESCAN_INFO)` once; `activate` does
    the same, and a state load and the editor's `values_changed` add
    `INFO` to the `VALUES` rescan they ask for.
  - VST 3: `getParameterInfo` gives the current title, short title and
    units; `restartComponent(kParamTitlesChanged)` is asked for once at
    `setActive`, `setState`, `setComponentState` or `setComponentHandler`,
    and an editor's `values_changed` asks for values and titles in one
    restart. VST 3 offers no call on the main thread to ask for, so a
    rename waits for one of these.
  - AU: `ParameterInfo` gives the current name and picks the unit from the
    current unit text; `Initialize` and a restored `ClassInfo` tell the
    listeners of `kAudioUnitProperty_ParameterList` once.
  - LV2: hosts see the names in the shipped Turtle files only.
  Tested: renames on one thread while others read them, the count never
  waiting for a writer that holds the lock, sixty renames coalescing into
  one change; polling while another thread renames uses no heap
  (`manguebyte-plugin`'s `realtime.rs`), nor do CLAP blocks run during
  renames; one CLAP `INFO` rescan per batch, at activation, and with the
  values at a state load and from the editor; one VST 3 title restart per
  batch and with the values from the editor; one AU parameter-list notice
  per batch; and `manguebyte-host` listing the new names of a plugin
  hosted through both wrappers in process. Not tried in a DAW
  (TECH_DEBT item 113).
- **Identity at run time** ([ADR 0012](docs/adr/0012-plugin-identity-at-run-time.md)).
  `Plugin::info()` gives a plugin's id, name, vendor, version and
  description, `Plugin::INFO` unless overridden, so one pre-built engine
  copied to several files, each with its own identity in data the copy
  carries, is several plugins. `plugin_info::<P>()` asks it once per
  plugin type, outside any lock but a brief one, and keeps it for the life
  of the library; the kind is always `INFO`'s, and an id that
  `is_valid_id` refuses (empty, white space, control characters) makes
  the whole of `INFO` the identity. `library_path()` names the file the
  plugin's code was loaded from, from what a wrapper recorded with
  `set_library_path` or else from `manguebyte_core::module::file`, and is
  known inside `info`.
  - CLAP: the descriptor and the id `create_plugin` takes come from
    `plugin_info`; `clap_entry.init` records the path the host gives when
    it names a file.
  - VST 3: `getFactoryInfo`, every class info and the class id
    (`class_id` of the run-time id, worked out once when the factory is
    made).
  - AU: the codes in the state dictionary and in the `Info.plist`
    `export_au!`'s hidden function writes.
  - LV2: `plugin_descriptor::<P>()` builds the descriptor on first use
    with the run-time URI and leaks it once, as the CLAP descriptor is;
    `descriptor!` now calls it, and `lv2_descriptor` gives null rather
    than unwinding if `info` panics. `plugin_uri` and the Turtle follow.
  - Saved state names the run-time id and takes only state with it: two
    copies with different ids refuse each other's state
    (`StateError::WrongPlugin`). The `Harness` checks and names that id.
  - `plugins/identity-probe` (not published) reads its identity from
    bytes appended to its library; its test hosts two copies of one
    library with different identities in one process through
    `manguebyte-host`: two CLAP descriptors, two VST 3 class ids, audio
    and state in each, and on Windows both editors open at once in real
    windows, through CLAP and VST 3, with window classes of two modules.
  - `cargo-mangue`: `layout::plan` and `bundle::write` are documented as
    public API for programs that bundle plugins without cargo, with an
    example of `write`.
- **Layouts** (issue #15). `Plugin::LAYOUTS` lists every layout a plugin
  can run with, and `Plugin::set_layout` tells it the one the host chose,
  right before every `prepare`. A wrapper offers the entries with the
  buses of `Plugin::LAYOUT`, any width, the sidechain optional
  (`AudioLayout::fits`, `offered_layouts`); `AudioLayout::with_sidechain`
  and `AudioLayout::MONO_INSTRUMENT` help write the list, and
  `Harness::with_layout` runs one in a test.
  - VST 3: `setBusArrangements` accepts the arrangements of the layouts
    offered and refuses others, `getBusArrangement` and `getBusInfo`
    report the choice, and `activateBus` switching the sidechain off runs
    the same layout without it when the plugin lists one.
  - CLAP: `audio-ports-config` offers each layout as a configuration, and
    `audio-ports-activation` switches the sidechain off.
  - AU: `SupportedNumChannels` lists the layouts, each element's stream
    format takes any width they give it, and `Initialize` refuses widths
    that add up to none of them.
  - LV2 describes its ports in the bundle and runs `LAYOUT`.
- **64-bit audio.** VST 3 accepts `kSample64` and every CLAP port declares
  `CLAP_AUDIO_PORT_SUPPORTS_64BITS`. Both run the plugin's 32-bit path:
  64-bit input is rounded to `f32` and the output widened, so the result
  is the 32-bit one exactly, whatever the block sizes, as the tests check
  through each format's interface. Steinberg's validator now runs its
  double-precision suite on both example plugins, and passes it.
- **More CLAP extensions** (issue #14).
  - Per-note automation: `CLAP_EVENT_PARAM_VALUE` with a note id or a key
    becomes `EventKind::NoteParamValue` for a parameter marked
    `per_note()` (`ParamFlags::per_note`), which also declares the
    per-note-id and per-key automation and modulation flags. `Synth`
    hands it to the voice of that note through `Voice::set_note_param`;
    the parameter keeps its value, and `flush` never stores such a value.
  - A modulation amount is converted around the parameter's value on the
    modulation's frame, as automation earlier in the block left it, so
    per-note modulation no longer depends on where the host cuts blocks
    (TECH_DEBT 26).
  - `voice-info` from `Plugin::voice_info` (`VoiceInfo`), read on each
    activation, with the host told when it changed; `note-name` from
    `Plugin::NOTE_NAMES` (`NoteName`).
  - `CLAP_EVENT_TRANSPORT` inside a block cuts it there: each piece
    reaches the plugin with its own events, sidechain, output frames and
    transport, as LV2 does with `time:Position` (TECH_DEBT 86).
  - The CLAP host (`manguebyte-host`) sends `NoteParamValue` to a hosted
    plugin as a per-note parameter value.
- **Tail** (issue [#25](https://github.com/alessonqueirozdev-hub/manguebyte/issues/25)).
  `Plugin::tail_samples` says how long a plugin goes on sounding after
  its input stops, as a `Tail`: `None`, `Samples(n)` or `Infinite`, the
  default. It is read when the plugin is activated, as the latency is.
  VST 3 reports it from `getTailSamples`, CLAP through the new `tail`
  extension, and AU as `kAudioUnitProperty_TailTime`, in seconds, with
  the host told when initializing changes it. A finite tail is never
  reported as infinite: it is clamped to `kInfiniteTail - 1` in VST 3
  and `i32::MAX - 1` in CLAP. AU has no infinite value, so an infinite
  tail is 2,000 s, which stays inside an `i32` of frames at 768 kHz; AU
  units that state no tail now report 2,000 s instead of 0. Mangue
  Pluck states its longest release plus its reverb's decay; Mangue Duck
  states none.
- **Notes out of AU and LV2** (TECH_DEBT 82). An Audio Unit that sends
  notes has one MIDI output (`kAudioUnitProperty_MIDIOutputCallbackInfo`)
  and hands the host's `kAudioUnitProperty_MIDIOutputCallback` a
  `MIDIPacketList` after each render, each message stamped with its
  frame. An LV2 plugin that sends notes writes them on its notify port,
  whose Turtle then says `atom:supports midi:MidiEvent`. Both send MIDI
  1.0 by the default translation, through `OutputTranslator`, from memory
  set aside before audio runs.
- Limits: TECH_DEBT 91.
- **Device settings for a standalone plugin** ([ADR 0021](docs/adr/0021-standalone-device-settings.md)).
  The standalone runner runs its engine under a `DeviceManager`, on the
  devices `StandaloneOptions::settings` names: a `StandaloneSettings`
  with the output and input devices by stable identifier (and a name to
  find them by), the sample rate, the hardware buffer size, channel
  counts and the MIDI input ports (`MidiInputs::All`, which also takes
  ports plugged in later, `MidiInputs::NONE` or a list). What cannot be
  had falls back, and `Standalone::report` says so.
  - While the plugin plays: `choices` lists the hosts, the devices with
    the rates and buffer sizes each accepts, and the MIDI input ports,
    open or not; `apply_settings`, `set_host`, `set_output_device`,
    `set_input_device`, `set_sample_rate`, `set_buffer_size` and
    `set_midi_input` change them with the same plugin instance, its
    parameters, state and editor untouched. Each returns a
    `SettingsReport`: the devices that play, their rate, buffer and
    channels, the plugin's rate and whether it was prepared again, the
    open ports, the fallbacks, the swap and any error; a change that
    fails is undone.
  - `StandaloneOptions::rate_policy`: under `RatePolicy::FollowDevice`,
    the default, a device at another rate prepares the plugin again at
    it, after a faded gap; under `RatePolicy::Fixed` the plugin keeps its
    rate, the device is resampled at its edge, and a change of device
    crossfades where the system can play both.
  - `StandaloneSettings` is written as text, the device setup's lines
    under a header of its own, for a program to save with its session
    and hand back in the next run's options.
  - `poll_devices` follows devices and ports as they come and go;
    `start_on` runs on any device manager, such as the headless one;
    `params_arc` hands an editor the parameters; `Engine` implements
    `AudioCallback` and gains `prepare_for`.
  - Tested on the headless backend, with the audio path under the
    counting allocator before and after a change of device. No
    ready-made settings view yet. Limits: TECH_DEBT 114.
- **The MIDI output port of a standalone plugin in its settings**
  ([ADR 0023](docs/adr/0023-standalone-midi-output.md)). The port a
  plugin that sends notes sends them to is opened by the device manager
  the plugin runs under, so it runs on the headless backend too.
  - `StandaloneSettings::midi_output` (a port by identifier, found by
    name when that changed) and `midi_output_mpe` (an MPE zone, or plain
    MIDI 1.0), saved in the settings' text as the device setup's
    `midi_output` key and a new `midi_output_mpe` key; the version stays
    1, and the text of before reads as no output.
  - While the plugin plays: `Standalone::set_midi_output` changes the
    port without touching the audio, `set_midi_output_mpe` the protocol
    from the engine's next block, and `apply_settings` and
    `poll_devices` open, close and follow the port as it comes and goes.
    `choices` lists the output ports (`SettingsChoices::midi_outputs`),
    `SettingsReport::midi_output` names the open one and its `Display`
    says where notes go; a missing port is a `Fallback::MidiPortMissing`
    and falls back to none.
  - No note hangs: the port that is left is sent a note-off for each
    note it plays and its sustain pedals are lifted, and the plugin's
    later note-offs for those notes are not sent anywhere, so every
    note-on reaches one port and that port one note-off for it. The
    audio thread only queues the notes; the engine takes a new protocol
    over a wait-free hand-over and ends the old one's notes there.
  - Tested in `tests/midi_output.rs` (choosing by identifier, a missing
    port, hot-plug, a change of port and of MPE, notes from a device
    thread while ports and protocols change) and `tests/realtime.rs`
    (no heap use while the output changes under flowing notes).
    `start_with_midi_output` stays as a path that fills the settings.
    Limits: TECH_DEBT 116.

### Hosting

- `manguebyte-host` reads a hosted plugin's auxiliary output buses in
  every format: `ClapProcessor`, `Vst3Processor`, `Lv2Processor` and
  `AuProcessor::process_with_aux` copy the output buses after the main
  one into buffers the caller owns, on the block's frames, without
  allocating. Buses are switched before activation with
  `ClapPlugin::set_audio_port_active` (`audio-ports-activation`),
  `Vst3Plugin::set_audio_output_active` (in place of the plugin's
  default for `activateBus`) and `Lv2Plugin::set_aux_output_active`
  (optional ports left unconnected); an Audio Unit's elements after the
  main one are rendered with the main output's time stamp. The LV2 host
  reads `pg:group` and the groups' labels (`PortInfo::group`,
  `Lv2PluginInfo::port_groups`): outputs in a group other than the first
  output's are buses, listed by `Lv2Plugin::aux_outputs`.
  `tests/aux_outputs.rs` hosts an organ with four stereo buses through
  the framework's own wrappers in all four formats: names and widths as
  each host reports them, each bus its own signal on every frame, a bus
  switched off silent and never given to the plugin, no heap use.

- `manguebyte-host` reads the notes and MIDI that hosted LV2 and Audio
  Unit plugins send: `Lv2Processor::output_events` reads the output atom
  sequences that carry `midi:MidiEvent` after each run, and
  `AuProcessor::output_events` what the unit sends through
  `kAudioUnitProperty_MIDIOutputCallback`, registered when the unit offers
  one; each event on its frame of the whole block, however the block is
  cut, at most 4,096 per block, the rest counted in `lost_events`, and
  nothing allocated while processing. MIDI 1.0 becomes framework events as
  the CLAP and VST 3 hosts already make it (notes, poly pressure as note
  pressure, the rest as `EventKind::Midi`). `Plugin::activate_processor`
  gives an `any::AnyProcessor`, whose `output_events` hands over a hosted
  plugin's events in one type for all four formats; `Plugin::activate`
  is unchanged. `Lv2Library::from_entry` hosts an LV2 plugin linked into
  the program, from its bundle's Turtle files. Tested through the real LV2 and AU wrappers in process, at
  four block and piece patterns, with an overflowing plugin, and the same
  plugin as CLAP, LV2 and AU giving the same events, and as VST 3 the
  same but for note ids and 7-bit values (TECH_DEBT 82).

- `manguebyte-host` opens the editors of the CLAP and VST 3 plugins it
  hosts (issue #5), through the same methods on `ClapPlugin` and
  `Vst3Plugin`: `open_editor` in a parent window (`editor::ParentWindow`,
  the type a plugin made with the framework receives), `editor_size`,
  `set_editor_size`, `set_editor_scale`, `close_editor`. What an editor
  asks for comes back from `pump` as `HostEvent::Editor` (a new size, to
  be shown or hidden, closed), and `pump` also fires the timers the editor
  registered; `next_editor_timer` says when they are next due, and
  `editor_fds` and `editor_fd_ready` hand the file descriptors it watches
  to the application's loop. CLAP: the host's `gui`, `timer-support` and
  `posix-fd-support`; VST 3: `IPlugView` with an `IPlugFrame`, content
  scale and, on X11 systems, `IRunLoop`. Dropping a plugin closes its
  editor first. The example plugins' editors are opened, resized,
  rescaled and closed in real Win32 windows, and a knob dragged in each
  format reaches the hosted processor; fake plugins check the order of
  calls, failures part-way through opening, calls from inside callbacks
  and from other threads. Not yet on macOS and Linux in real windows, and
  not for LV2 or AU (TECH_DEBT 95).

- `manguebyte-host` hosts Audio Units, version 2 (issue #4), in a new
  `au` module behind a feature of the same name, on by default.
  `au::components` lists what the system's registry holds
  (`AudioComponentFindNext`), `AuLibrary::system` and `AuLibrary::load`
  (a `.component` bundle, its `Info.plist` in XML or binary form) make
  instances through AudioToolbox (`AudioComponentInstanceNew`), on macOS;
  `AuLibrary::from_factory` makes them in process from a component's
  factory function, through its `AudioComponentPlugInInterface`, on every
  system. `AuPlugin` sets each element's stream format (32-bit float, one
  buffer a channel), `MaximumFramesPerSlice` (a unit that refuses keeps
  its own, and longer blocks are rendered in slices), the main channels
  as `SupportedNumChannels` allows (`set_channels`), and the host's
  transport callbacks; lists parameters in their own unit and range,
  with the unit's own text both ways; reads latency and tail; saves and
  restores `ClassInfo` as the XML of its property list (`.aupreset`
  form); and bypasses with `BypassEffect`. `AuProcessor` is a
  `Processor<f32>` that feeds the main input and the sidechain through
  render callbacks, schedules every parameter change on its frame with
  `AudioUnitScheduleParameters` and every note and MIDI message with
  `MusicDeviceMIDIEvent`, answers the transport callbacks for each slice
  from the `Transport` it is given, and allocates nothing while it
  renders. The example plugins hosted as Audio Units sound the same, bit
  for bit, as with no host, however the blocks fall.
- The one interface (`any`) has `Format::Au`, `Library::load` takes a
  `.component` bundle, and `Library::from(AuLibrary)`, `as_au` and
  `as_au_mut` reach the format's own types. The scanner finds
  `.component` bundles in `~/Library/Audio/Plug-Ins/Components` and
  `/Library/Audio/Plug-Ins/Components` and instantiates each unit in a
  process of its own, so a unit that crashes or hangs is reported
  (`manguebyte-scan --manguebyte-scan au <path>`).
- The AU host shares the AU wrapper's declarations of Apple's C interface
  (`manguebyte_au::sys`) rather than declaring them again; the MIDI 1.0
  conversion of notes moved from the LV2 host to a module both use.
- Limits: TECH_DEBT 93.

### User interface

- Zoom to fit and layouts by room, for an interface designed at one size that
  has to live in a smaller window or half a screen
  ([ADR 0027](docs/adr/0027-zoom-to-fit-and-responsive-layouts.md),
  [TECH_DEBT](docs/TECH_DEBT.md) item 122).
  `manguebyte_gui::Editor::with_zoom_to_fit(min_zoom)` keeps the layout at the
  editor's own size, the zoom being the smaller of window over design on the
  two axes, applied as the root's scale; with `Resize::Free` or `Ratio` a
  resize changes the zoom and does not reflow. Paint, hit testing, pointer
  events, assistive technology's bounds and the text caret are in the same
  zoomed space. The layout sits in the middle of the window, with bars in the
  theme's background colour that take no clicks and leave the focus where it
  is. Below `min_zoom` the zoom stops there and the layout reflows in the room
  there is. `Editor::with_real_size_below(window)` turns the zoom off below a
  window size. It works in a host and in an application's window
  (`open_in_app`); `HeadlessEditor` clicks in the design's pixels with the zoom
  applied underneath, and has `origin`.
  `manguebyte_ui::responsive(children).below(size)`, with `margin`, shows the
  first child that fits the room layout gives it (default margin
  `RESPONSIVE_MARGIN`, 16 logical pixels, on the way down). Every child is built
  once and kept with its state, through `Shown`; the choice is made during
  layout (`Widget::adapt`, for a node laid out as the new `Arrange::Adaptive`),
  and what comes into sight is polled in the same frame, so no frame shows the
  wrong child, the first included. A widget in a child that is hidden loses the
  focus, which goes nowhere until Tab or a click gives it again. `Window` has
  `present_at`, a pixmap at an origin in the window, and `present_color`.
  `Root` has `set_origin`, which `AccessEntry::device` counts from, `set_pointer`
  and `last_damage`, and `layout::rooms` works out the room to choose by: not
  snapped to device pixels, and on an axis with a smallest size not depending on
  the child showing, so a choice stays made however often the interface is laid
  out. A modal subtree inside a child a container hides is modal again when it
  is shown, and `PointerLeave` forgets where the pointer was, so a switch hovers
  nothing under a pointer that has gone. In an application's window a new scale
  runs no frame until its size has come.
  `examples/zoom_responsive.rs` shows both. Tested headless: clicks and focus at
  zooms of 0.7 and 1.3, with bars on either axis; bars in the theme's colour that
  take no clicks; bounds and the caret in the zoomed window; a zoom of 0.75 pixel
  for pixel the same layout drawn at scale 0.75; reflow below `min_zoom`; nothing
  drawn on a quiet frame; the full layout zoomed with the compact one at its real
  size, across the breakpoint both ways, in one frame; and a move between monitors
  that keeps the layout, the focus and what is being typed. Tested in real Win32
  windows as well, more narrowly: a child window at a host's scale of 1, at zooms
  of 1 and 1.5, with the screen read back, bars that take no clicks, a drag and the
  caret; and an application's window at the machine's scale, with bars read back
  and a click. No reflow or breakpoint, and no move between monitors, has run in a
  real window.

A new look and motion ([ADR 0011](docs/adr/0011-design-tokens-and-motion.md)),
with what they may cost the audio and the idle interface tested.

- `manguebyte-gfx`: soft shadows and glows, `Scene::shadow` and
  `Scene::stroke_shadow` with a `Shadow` (offset, blur, spread, colour), of
  any filled shape or stroked outline. The blur is three box passes each
  way on whole numbers, the same bit for bit on every machine; masks are
  kept in a renderer cache under their outline, box size and fill rule
  (`Renderer::shadow_cache`, `set_shadow_cache_limit`), so a shadow is
  blurred once and not every frame. Shadows never draw beyond their
  reach, which `Scene::bounds` includes (`Shadow::reach`,
  `Shadow::reach_exact`), so partial renders through them equal whole
  ones (`tests/shadows.rs`, golden images at 1x and 2x).
- Design tokens in layers: four surfaces with hairlines and a top
  highlight, three levels of text, one accent with a bright end and a
  soft tint, six categorical `Hue`s, success, warning and danger,
  `Elevation` (shadows `sm`, `md`, `lg` and the accent's glow), a radius
  scale (`Corners::sm` to `xl` and `full`), a `Spacing` scale, headings,
  captions and chips in `Typography`, and `Motion` tokens.
  `Theme::dark()`, the default, is deep and dark with a warm glow;
  `Theme::light()` is light and editorial without glow; both switch at
  run time. Ramps are designed in OKLCH and stored as constants. The
  accessibility check covers every text level on every surface, menus,
  selected rows, the text selection and each hue's text on its fill.
- Motion (`manguebyte_ui::motion`): `Animated<T>` values eased by the
  standard curve, any cubic Bézier or a spring, on the frame clock the
  root is given, polled, with no timer and no callback. The root eases a
  hover, a press and a focus-ring amount for every widget
  (`PaintCx::hover`, `press`, `focus_ring`) and draws a widget again only
  while one of its values moves; `Frame::animating` and
  `Root::is_animating` are true only while something moves.
  `UpdateCx::animate` ticks a widget's own values. Motion turns off with
  the theme (`Motion::enabled`) or the system: `Root::set_system_motion`,
  set from Windows' animation setting by the window glue
  (`manguebyte_window::system_motion`). The harness starts with motion
  off (`Harness::set_motion`).
- The focus ring shows only after the keyboard or assistive technology
  moved the focus (`Root::focus_visible`), as `:focus-visible` does, and
  is a soft accent ring around the control's face.
- Every widget restyled to the approved mockup: knobs with a lit face, a
  glowing value arc and a pointer; sliders, switches (the thumb on a
  spring) and meters with gradients; fields and combo boxes with an
  accent border while active; menus, tooltips and drag ghosts floating
  with a large shadow; thin scroll bars that fade in while a view scrolls
  or is hovered; lists with rounded rows, hover and selection tints, hue
  swatches and details (`ListData::hue`, `ListData::detail`); waveforms
  filled with a gradient and a brighter core of the root mean square
  (`Waveform::rms`, `Waveform::summary`), the loop tinted and markers on
  pills; keyboards with soft keys rounded at the foot, glowing lit keys and
  black keys with depth; the envelope with a gradient under a glowing
  curve; the zone map with rounded zones in categorical hues
  (`Zone::with_hue`) and name and range labels that are whole or left
  out, never cut, placed in the part of a zone no zone drawn above it
  covers, and never over each other. `card(child)` and `panel(child)` draw cards with a
  shadow; `pill(text)` is a title-bar button with a status dot and a
  primary style; `Label::heading` and `Label::caption`.
- `Widget::overflow` lets a widget draw past its rectangle (a card's or a
  menu's shadow); the root clips it there and draws that reach again when
  it changes. `Widget::hover_moved` tells a hovered widget where the
  pointer is.
- `examples/sampler_screen.rs` is the mockup's screen in both themes at
  1x, 1.25x and 2x; `examples/design_bench.rs` measures it. Limits:
  TECH_DEBT 99.

Scrolling, lists, drag and drop and pictures in `manguebyte-ui`
([ADR 0009](docs/adr/0009-scrolling-lists-and-drag-and-drop.md)), all
tested headless (`crates/manguebyte-ui/tests/views.rs`).

- `scroll_view(name, child)`: a viewport onto one child larger than
  itself, up and down, sideways (`.horizontal()`) or both (`.both()`).
  The wheel scrolls `Sizes::scroll_line` (40) a notch, and a touchpad's
  fractions of a notch add up exactly; Shift turns it sideways. The bars
  are drawn from the theme at the right and bottom edges, in room kept
  for them whether or not the child overflows: drag the thumb, press the
  track for a page. With the keyboard focus, which the view takes only
  when its child overflows, the arrows, Page Up, Page Down, Home and End
  scroll it. A view at its edge leaves the wheel to the view around it.
  Tab or assistive technology giving the focus to a widget out of sight
  scrolls every view it is in to it. `.position(State<Point>)` lets the
  application read and set the offset. Layout gains
  `Arrange::Scroll { x, y }`, `scroll_viewport` and
  `Placement::from_device`; the root moves what a view holds by its
  offset in whole device pixels and clips it to the viewport, so what is
  out of sight is neither drawn nor hit, and scrolling damages only the
  view, with the result equal to a whole repaint bit for bit at 1x,
  1.25x and 2x. `Root::scroll_metrics`, `UpdateCx::scroll`,
  `EventCx::scroll`, `EventCx::scroll_to` and `ScrollMetrics` let a
  widget of one's own be a scroll node.
- `list_view(name, data, state)`: rows an application keeps through
  `ListData` (row count, name, a revision number, and optionally its own
  row drawing, drag payloads and which drops it accepts), of which only
  those in sight are drawn and described. Rows are `Sizes::list_row` (24)
  tall; rows of different heights are not supported. Click, Ctrl+click
  and Shift+click selection; the arrows, Shift and Ctrl with them,
  Ctrl+Space, Page Up, Page Down, Home, End and Ctrl+A; typing the first
  letters of a row's name; activation by double click or Enter; the wheel
  and a bar. Everything is polled from a `ListState` (`Send`, so an
  editor spec can keep it): the selection, the keyboard's row, the offset,
  and `ListEvent::Activated` and `ListEvent::Dropped`. A test with 100 000
  rows checks that building, scrolling to the end and back, describing
  and selecting everything draw and ask for only the rows in sight (10 or
  11), that the offset stays exact at 2.4 million pixels, and that a
  steady list draws nothing.
- Drag and drop inside the interface (`manguebyte_ui::drag`): a widget
  starts a drag with `EventCx::start_drag(DragPayload::new(data,
  description))`, any `Send + Sync` type of the application's; targets
  accept or refuse it by type and place through `Widget::drag`
  (`DragEvent::Over`, `Left`, `Drop`, and `Ended` to the source); the root
  draws a ghost with the description over everything (a `DragItem` to
  assistive technology), scrolls scroll views and lists near whose edges
  the pointer rests, and cancels on Escape, a release where nothing
  accepts, a second button, `PointerCancel` or losing the window's focus.
  Lists drag their selected rows and show where a drop would go; tests
  reorder rows within a list and move them between two. `Root::dragging`
  and `Root::drop_target` say what is going on.
- `image(name, image)`: a picture fitted by `Fit::Contain`, `Cover`,
  `Stretch` or `None`, with a version per density
  (`.density`, `.with_density`): the least dense version with at least as
  many pixels as the screen is drawn. A 2x picture at scale 2 is copied
  pixel for pixel.
- Accessibility: roles `ScrollView`, `List`, `ListItem` and `DragItem`, a
  `selected` state, `AccessItem` for parts of a widget that are nodes of
  their own (`Widget::access_items`, `Widget::act_item`, `Root::act_item`,
  `AccessEntry::item`, `Found::item`), and `assert_accessible` checks that
  lists and scroll views have names and list items say whether they are
  selected. `Harness::wheel_by` sends fractions of a notch and sideways
  turns.
- `examples/views_demo.rs`: two lists with drag between them inside a
  scroll view, driven headless and written to PNG files.
- Limits: TECH_DEBT 96.

Application windows, files dropped from other programs and the system's
file dialogs ([ADR 0010](docs/adr/0010-application-windows.md)), tested
headless on every system and with real windows on Windows
(`crates/manguebyte-window/tests/app.rs`, `win32_app.rs`,
`crates/manguebyte-gui/tests/app_window.rs`, `win32_app_window.rs`).

- `manguebyte_window::App`: an application's own top-level windows and
  the loop that runs them. `App::open_window(AppWindowOptions, handler)`
  makes a window with a title, an inside of a size in logical pixels
  (made at the scale of the monitor it opens on), resizable or `fixed`,
  with `with_min_size` and `with_max_size`; it runs the same code as a
  child window for drawing, timers, input, the clipboard and the scale.
  The close button, Alt+F4, the window menu and the taskbar reach the
  handler as `Event::CloseRequested` and nothing else: the application
  closes the window with `close()`, or not. `App::run` is the thread's
  message loop until the last of the application's windows closes
  (`RunEnd::LastWindowClosed`), `quit` is asked (`RunEnd::Quit`) or
  someone posts `WM_QUIT` (`RunEnd::QuitMessage`); child windows of a
  host never need it. On Win32 `WM_GETMINMAXINFO` gives the system the
  limits, `WM_DPICHANGED` changes the scale and then takes the suggested
  rectangle, a minimised window keeps its back buffer, and keys the
  handler leaves go to the default handling. `set_title`, `title`,
  `size_limits` and `is_app_window` on every window. `App::headless`
  runs steps a test posts (`HeadlessApp::post`) in place of messages, and
  `Headless` gains `request_close`, `drag_frame_to` and `move_to_monitor`.
- File drops: a window made `with_file_drops` hears `Event::DragEnter`,
  `DragOver`, `DragLeave` and `Drop`, reads what the drag carries
  (`DragData`: paths and text) with `drag_data`, and takes or refuses it
  by its answer, which the system shows with its cursor (a copy, or a
  link where only that is allowed, never a move). A drag that comes while
  the handler runs is refused and heard at the next move. On Win32 it is
  an `IDropTarget` of the crate's own, registered with `RegisterDragDrop`
  only on a single-threaded apartment and revoked in `WM_DESTROY`; an
  `App` initialises OLE for its thread, a child window never does for a
  host's. `Headless::drag_enter`, `drag_over`, `drop_at`, `drop_files`.
- File dialogs: `open_files`, `pick_folder` and `save_file` on a window,
  or through a `Dialogs` handle an interface keeps, described by a
  `FileDialog` (title, `FileFilter`s, starting folder, the name a save
  offers, several files or one), return `Option<Vec<PathBuf>>` or
  `Option<PathBuf>`, `None` for a cancel. On Win32 they are
  `IFileOpenDialog` and `IFileSaveDialog`, modal to the window's
  top-level window. A headless window answers what the test scripted
  (`Headless::answer_next_dialog`, `on_next_dialog`, which may drive the
  window while the dialog is "open") and records what was asked
  (`take_dialogs`). Showing the system's dialogs is tested by hand only;
  the tests configure them through COM and read them back
  (`testing::prepare_dialog`).
- `manguebyte-ui`: `Root::file_drop(FileDrop, &DropData)` runs a drag
  from another program as a drag of the interface's own with no source
  and no ghost, so widgets take files through `Widget::drag` with a
  payload holding the `DropData` (`DropData::has_file_with_extension`).
- `manguebyte-gui`: `Editor::open_in_app` and `open_app_window` show an
  interface in an application window and return an `AppEditor`
  (`on_close_request`, `dialogs`, `set_visible`); gestures set the
  parameters given, as a standalone program's host would.
  `Editor::with_file_drops` lets an editor inside a host take drops.
  `HeadlessEditor` drags files. `examples/app_window.rs` lists the files
  dropped on it and opens the three dialogs.
- `win32::testing` (feature `testing`): `Drag` plays a drag against a
  window's registered drop target with a real `IDataObject` of its own,
  `Ole`, `is_drop_target`, `tracking_limits`, `dpi_changed`,
  `window_title`, `window_rect`, `is_resizable`, `post_quit`, and
  `Message::Close` and `Message::SysCommandClose`.
- Limits: TECH_DEBT 97.

Audio widgets in `manguebyte-ui`, for a sampler's screen: a waveform
view, a piano keyboard, an envelope editor and a zone map, each tested
headless for its behaviour, its accessibility, and a partial repaint
equal to a whole one bit for bit at 1x, 1.25x and 2x
(`crates/manguebyte-ui/tests/waveform.rs`, `keyboard.rs`, `envelope.rs`,
`zone_map.rs`).

- `Waveform`: a sample buffer of any number of `f32` channels
  (`new`, `from_shared`, `from_interleaved`) with a summary of the lowest
  and highest sample of every block of 64, 128, ... frames, about a
  sixteenth of the buffer's size. `min_max(channel, frames)` is exact (a
  test checks it against reading every sample) and reads at most 126
  samples and two entries a level; `samples_read` counts what queries
  read, and a test draws a ten-minute file at 2x reading less than 1.2 %
  of it, and nothing more while the playhead moves. `zero_crossing_near`
  and `zero_crossing_beyond`.
- `waveform_view(name, WaveformState)`: a lane per channel, a span per
  device pixel column (`Scene::columns`), or a line through the samples
  past a frame per device pixel, kept until the frames shown change.
  Ctrl and the wheel, or a touchpad's pinch, zoom around the pointer
  (`ZOOM_STEP`, at most `MAX_PIXELS_PER_FRAME`); the wheel scrolls and
  hands on at an end. `Marker`s the application defines are dragged
  from where they were taken, within `MarkerOrder` rules, onto the
  nearest zero crossing if `set_snap_to_zero`; `set_sample_points` makes
  a sampler's start, end and loop with their rules. A drag elsewhere
  selects; a click reports where. Up and Down choose a marker, Left and
  Right move it a pixel's worth (Shift a frame, or to the next zero
  crossing), Home and End as far as its rules allow, `+` and `-` zoom.
  `WaveformState` holds the sample, the frames shown, the selection,
  the markers and the playhead, and `WaveformEvent`s (`MarkerMoved`,
  `Selected`, `Clicked`). Markers are sliders to assistive technology,
  in seconds and frames.
- `KeySpan`: notes laid out a column each, the white keys sharing an
  octave as a piano's do (`column`, `white_key`, `note_at`, `PIANO`,
  `KEYS_61`), so that widgets over the same span line up key for key.
  `note_name` ("C4" for 60) and `note_name_portuguese` ("Dó4").
- `piano_keyboard(name, span, KeyboardState)`: a press plays a key with
  a velocity from 1 at its top to 127 at its bottom, a drag plays a
  glissando, and with the focus the letters A to ' play an octave and a
  half (Z and X move it, `computer_keys(false)` turns them off), the
  arrows choose a key and Space plays it. `NoteEvent::On` and `Off` are
  polled from the state, one of each per key however many ways it is
  held; closing the interface stops what it holds. The application
  lights notes (`set_sounding`) and marks `KeyRange`s with their roots.
  Each key is a button named by its note (`note_names` for others),
  pressed to hold it.
- `envelope(name, attack, decay, sustain, release)`: an ADSR curve whose
  corners are dragged as gestures on the parameters, as a knob's are
  (two at once for the end of the decay); `attack_curve`,
  `decay_curve` and `release_curve` bend its segments and drag up and
  down. Escape cancels a drag, Alt and a click reset, a double click or
  Enter types a value, the wheel and the keys step the part chosen
  (Left and Right choose it); each part is a slider to assistive
  technology.
- `zone_map(name, span, ZoneMapState)`: `Zone`s of keys by velocities,
  selected by clicks and by a band, moved by whole keys and velocities
  within the map, resized by their edges and corners, with overlaps
  marked; Page Up and Down, the arrows (with Shift, Alt, Alt and Shift),
  Delete, Ctrl+A and Escape do the same from the keyboard. Drags it
  `takes` make zones where they land, one a key: files from other
  programs by default, rows of a `list_view` when the application says
  how to name them. `ZoneEvent::Edited`, `Created` and `Removed`. Zones
  are list items to assistive technology, saying their keys, velocities,
  root and overlaps.
- The theme gains `Palette::key_white` and `key_black`.
- `examples/sampler_screen.rs` composes the four with a list of samples
  and writes the screen to PNG files at 2x and 1.25x;
  `manguebyte-gui`'s `examples/sampler_window.rs` opens it in an
  application window on Windows.
- Limits: TECH_DEBT 98. The spectrum view and the EQ editor are not
  started.

Texts that change while the window is open, such as names that follow
the language the person picks:

- `TextSource`: a text a widget shows or is named by, fixed or read once
  per frame from a source of anything that reads as text (`String`,
  `&'static str`, `Arc<str>`) or from a `State<String>`, which is read
  again only when its version moves and kept shared, not copied. It is
  read once when made, and polling makes no heap call unless the source
  does: a closure that builds a `String` builds one every frame, one that
  returns a `&'static str` from a table does not.
- `Knob`, `Slider`, `Toggle` and `ComboBox` gain `label_source`; a new
  name lays out again, draws the control again and is told to assistive
  technology. `list_view_named`, `zone_map_named`, `waveform_view_named`
  and `piano_keyboard_named` take the accessible name as a `TextSource`;
  those names are not drawn, so a new one only reaches assistive
  technology. `Label::dynamic` takes any source that reads as text, and
  `Label::from_source` is new. The fixed-string calls are unchanged.
- `UpdateCx::request_access_update`: a widget says its description
  changed in a way a screen reader should hear about. `Frame::access`
  and `Root::access_updates` list those widgets for the frame, in tree
  order, for a window layer to send to the platform (no platform adapter
  exists yet, TECH_DEBT 40); `testing::Harness::access_updates` shows
  them. Labels and the widgets above report their changed names.
- Tested headless (`tests/dynamic_text.rs`, `motion.rs`, `realtime.rs`):
  a screen of all eight widgets named from one table in English,
  Portuguese and Spanish renames every one in the frame after the switch,
  for the scene and for the screen reader, draws again only the four that
  draw their names, and draws nothing in the frame after; a name that
  grows lays out again without overlapping its neighbours at 1x, 1.25x
  and 2x; steady frames before and after a switch make no heap call; the
  screen is idle before and after a switch. Limits: TECH_DEBT 102.

Navigation, action buttons and a confirmation dialog inside the window,
for screens that switch what part of a window shows (Parabolic's Synth,
Effects and Presets pages, Caecilia's organ divisions)
([ADR 0013](docs/adr/0013-pages-and-modal-dialogs.md)):

- `tabs(name, selected)` and `sidebar(name, selected)` build `Pages`:
  `.page(title, view)`, `.icon(Icon)` for the last page and
  `.section(title)` headers. The page shown is the one a `State<usize>`
  says (a number past the last shows the last); a click, the arrows
  along the bar (Left and Right for tabs, Up and Down for a sidebar),
  Home and End, Control+Tab and Control+Shift+Tab from anywhere inside
  the pages, assistive technology and the application all set it. The
  bar is one Tab stop, a `Role::TabList` whose tabs are `Role::Tab`
  items that say whether they are selected; each page is inside a
  `Role::TabPanel` named as its tab; section headers are label items.
  Every name is a `TextSource`. The selection indicator (an underline
  for tabs, a tinted row with an accent bar for a sidebar) slides over
  the base duration and jumps with motion off.
- Switching pages builds nothing again. Hidden pages are kept with
  their widgets' state but are not polled, measured, laid out, drawn,
  hit, focused or described, and ask for no frames: an idle hidden page
  costs nothing. A switch lays out again and draws the bar and the
  content area only. A widget in the page being hidden loses the focus.
  This is general: a widget can show only some of its children
  (`UpdateCx::show`, `Shown`), and `Root::access` is `None` for what is
  hidden.
- `action_button(label)`: an `ActionButton` with a `TextSource` label,
  `.primary()`, secondary by default, or `.destructive()` (the theme's
  danger colour), an optional `Icon`, `.disabled()` or
  `.enabled(source)` (drawn faded, not focusable, described as
  disabled), the root's eased hover, press and focus ring, and a count
  of presses in a `State<u64>` the application polls. A click takes the
  focus. `Icon` is a small drawing in the colour of its text.
- `confirm_dialog(state, title, message)` and
  `IntoView::with_dialog`: a `ConfirmDialog` over a view, a scrim and a
  card with the large elevation, a title, a message and two action
  buttons (`.confirm_label`, `.cancel_label`, `.destructive()`,
  `.cancel_by_default()`). The application opens it through a
  `DialogState` (`open`, or `ActionButton::opens`) and polls the answer
  (`result`, `take_result`, a `DialogResult`), as other results in the
  interface are polled. While it is open the rest of the window takes no
  pointer, focus or actions, Tab goes round its buttons, and every key
  is its own: Escape cancels and Enter presses the button with the
  focus, or the default one. It opens with the focus on its default
  button and gives the focus back to whoever had it when it closes. It
  is a `Role::Dialog` named by its title and described by its message.
  The machinery is general: `UpdateCx::set_modal`, `Root::modal` and
  `UpdateCx::request_focus`.
- Accessibility: roles `TabList`, `Tab`, `TabPanel` and `Dialog`; the
  check asks tabs to say whether they are selected and tab lists, tab
  panels and dialogs to have a name.
- Tested headless (`tests/navigation.rs`, `buttons.rs`, `dialog.rs`,
  `golden.rs`, `realtime.rs`): the keys and Control+Tab, roles, names and
  selected states, hidden pages never polled, painted or measured and
  asking for no frames over 200 frames, widget state and scroll offsets
  kept over round trips with the same widgets, the damage of a switch
  inside the bar and the content area at 1x, 1.25x and 2x, the indicator's
  frames with motion and its jump without, the three button looks, the
  disabled state, hover and press motion damage, the dialog's focus
  trap, Escape and Enter, focus returned to the opener, the scrim taking
  the pointer, a language switch renaming tabs, panels, buttons and the
  open dialog in the next frame, steady frames with pages and an open
  dialog making no heap call, and golden images of the tab bar, the
  sidebar, the buttons and the dialog at 1x and 2x in both themes.
  `examples/pages_demo.rs` draws a Parabolic-like screen and an organ
  console. Limits: TECH_DEBT 105.

Wheels and oscillator views for a synth's page, which Parabolic asked
for, and the waveform view's moiré fixed:

- `pitch_wheel(name, binding)` and `mod_wheel(name, binding)`: a ridged
  wheel in a recessed slot, the ridges moving as it turns, the stretch
  from rest tinted and the value a glowing accent bar, its name (a
  `TextSource`) under it. Bound to a `ParamHandle` through gestures, as a
  knob is, or to a `WheelState` the application polls (`take`, the
  person's moves only; `midi_pitch_bend`, `midi_controller`, `is_held`)
  and sets from MIDI it receives; its value is an atomic the audio
  thread may read. Dragging (the slot's height a whole travel, ten times
  finer with Shift), the mouse wheel and the keys (arrows, Page Up and
  Page Down, Home and End) move it; a double click puts it back at
  rest. The pitch bend wheel springs back to the middle on the theme's
  spring, jumping with motion off, when a drag ends, when the key that
  moved it comes up, when the focus leaves it and `BEND_RETURN_AFTER`
  (300 ms) after the mouse wheel last turned it, sending the values it
  passes through; bound to a parameter the hold and the spring back are
  one gesture. The modulation wheel stays. Each is a slider to assistive
  technology, with its value as text.
- `WaveData`: what the oscillator views show, one cycle from a slice of
  samples, frames of equal length, or a `manguebyte_dsp::Wavetable`'s
  frames read from its richest level, set by the application off the
  audio thread and polled by version. `wave_view(name, data)` draws one
  cycle as a glowing line over a fill to the centre line, at a polled
  fractional position between frames (`.position(source)`).
  `wavetable_view(name, data, position)` stacks up to
  `MAX_STACKED_FRAMES` (32) frames in depth, each hiding what is behind
  it, and lights the frame at the polled position over the stack; the
  stack is rendered once into a picture of the view and copied pixel for
  pixel while only the position moves. Both draw again only when the
  data or the position changes; fills and glows are columns
  (`Scene::columns`). Measured optimised on the development machine: a
  position change costs about 3 ms (1x) and 7 ms (2x) for a wavetable
  view of 300 by 180, 2 and 5 ms for a cycle view of 160 by 96.
  `manguebyte-ui` depends on `manguebyte-dsp` directly now (it already
  did through `manguebyte-plugin`).
- `waveform_view`: a pure 196 Hz sine, 1.5 s across 1340 pixels (54
  frames and a fifth of a cycle per column), drew as separate spikes
  with vertical bands of moiré. The columns were exact; each saw a fifth
  of a cycle. The view now measures the waveform's cycle around each
  column from where its line turns and, where a cycle is six logical
  pixels or shorter, widens each column's span to the whole cycle (part
  of the way up to twelve), so a low tone zoomed out is a solid band. A
  column's span is the line through the samples across the column, its
  edges interpolated, grown by half the line's width; the core's root
  mean square is averaged with falling weights over about a cycle and no
  longer drawn outside the span. From two frames per device pixel down
  to one, the anti-aliased line through the samples takes over
  gradually, the columns in the line's colour, so zooming through does
  not jump.
- Tested headless (`tests/wheels.rs`, `wavetable.rs`, `waveform.rs`,
  `realtime.rs`, `golden.rs`): the spring's frames, its overshoot and its
  values reported to the application, the jump with motion off, keys
  held and released, the mouse wheel's pause, double clicks, gestures on
  parameters and host automation, assistive technology, names following
  the language, damage inside the widget and partial repaints equal to
  whole ones at 1x, 1.25x and 2x, idle frames drawing nothing and steady
  frames making no heap call; samples and wavetable frames drawn where
  they are, the lit frame moving with the position, redraws only on a
  change; every column of the reported tone lit across its envelope and
  of even ink, an unbroken line zoomed in, and the ink changing by less
  than 4 % a step of 3 % zoom through the change from columns to a line.
  Golden images of the wheels and the oscillator views at 1x and 2x in
  both themes. `examples/synth_screen.rs` draws a synth's page with all
  three. Limits: TECH_DEBT 109.

Floating panels for an effect chain, which Parabolic asked for:

- `floating_panel(title, open, position, content)` and
  `IntoView::with_panels`: `FloatingPanel`s over a view, inside the
  window (never a window of the system's, so the same in a standalone
  program and a plugin editor), with no scrim and nothing modal: the
  view around and under them goes on taking the pointer, the keys and
  assistive technology. A panel is a card on the overlay surface with
  the large shadow, a title bar (its title a `TextSource`) with a close
  button (`.close_label`), and any view inside, at its natural size,
  laid out again when that changes. It is open while a `State<bool>` is
  `true`, as tabs follow a `State<usize>`; the close button and Escape
  set it to `false`, and `Pill::opens` sets it to `true`. Its top-left
  corner follows a `State<Point>`, which dragging the title bar writes,
  so a project keeps where each panel was; it is always kept inside the
  view, without the state changing when a window is too small for it.
  Several can be open; a press on one, the focus moving into one and
  opening one bring it to the front. Opening gives the focus to the
  first widget inside (Tab goes through the content, then the close
  button); closing gives it back to the widget that had it, or to the
  pill pressed to open it, if the focus was inside or nowhere. Escape
  closes the panel with the focus and no other. A closed panel is hidden
  and costs nothing. It is a `Role::Region` named by its title.
- The machinery is general (ADR 0019): `UpdateCx::float_at` makes any
  widget float over its siblings at a position inside its parent,
  moved after layout by whole device pixels as a scrolled subtree is;
  `UpdateCx::raise` brings one in front; the root draws and hit-tests
  in a drawing order where each node's floating children follow its
  others in the order they were raised (`Root::scene` is in that order);
  `EventCx::floating` gives a widget the `FloatMetrics` of the floating
  widget it is in; `UpdateCx::focus_within` gives the focus to the first
  widget inside and, for a floating widget, back to the opener when it
  hides its inside. `TITLE_BAR_HEIGHT` is a panel's title bar height.
- Accessibility: role `Region`, which the check asks to have a name.
- Tested headless (`tests/panels.rs`, `golden.rs`, `realtime.rs`):
  opening and closing from the state, the close button, a pill and
  assistive technology; dragging by the title bar with the panel kept
  inside the window and on device pixels at 1x, 1.25x and 2x; the
  position written to the state and restored by a new interface from
  it, and kept inside a smaller window without changing the state;
  z-order by a press, by the focus and by opening again; a knob beside
  the panels and one inside them turning, and one covered by a panel not
  hit; Escape closing only the panel with the focus; the focus going in
  and back by the keys and the pointer; the region named and renamed by
  a language switch, which resizes it; the damage of opening, of every
  step of a drag and of closing inside the old and new rectangles with
  the shadow's reach, and the buffer equal to a whole repaint and to a
  new interface drawn from the same states; a dialog over open panels;
  a closed panel never polled; steady frames with panels open, after a
  move and after a language switch, making no heap call; golden images
  in both themes at 1x and 2x. `examples/effect_chain.rs` draws an effect
  chain of pills opening panels over a keyboard. Limits: TECH_DEBT 112.
- **An audio settings view for standalone programs**
  ([ADR 0022](docs/adr/0022-audio-settings-view.md)), the role of JUCE's
  `AudioDeviceSelectorComponent`.
  - `ComboBox::from_state` lists the `Choices` in a `State<Choices>` (texts
    and the position chosen, which a list of devices that come and go
    needs) and sets the choice when the person picks, with the same keys,
    wheel, menu and description as the parameter-bound combo box, a
    `placeholder` while nothing is chosen, and a pick from a menu opened
    before the list changed found again by its text. `Toggle::from_state`
    turns a `State<bool>` over. The parameter-bound API is unchanged.
  - `Shown::First(n)`: a container shows the first `n` of its children,
    so a list of controls whose length changes is built once as slots.
  - `manguebyte_ui::audio_settings`: `AudioSettings::view` shows an
    `AudioSettingsModel` (output and input `DeviceItem`s, sample rates,
    buffer sizes, `MidiPortItem`s and the report's text) as combo boxes
    for the output device, the input device (left out for an
    instrument), the sample rate and the buffer size, a switch for each
    MIDI input port (up to `MAX_MIDI_PORTS`) and the report's lines (up
    to `REPORT_LINES`). `take_requests` returns an `AudioSettingsRequest`
    for each section the person changed (`Output`, `Input`, `SampleRate`,
    `BufferSize`, `MidiInput`), once; `set_model` shows what runs now. No
    dependency on the device crates; `AudioSettings` is `Send` and `Sync`.
  - `manguebyte_gui::audio_settings` (new feature `standalone`, turned on
    by the umbrella crate's `gui` and `standalone` together): `sync`
    carries the requests out on a `Standalone`, follows hot-plug through
    `poll_devices` and fills the model in again only when something
    changed; `apply`, `model` and `model_from` are its parts.
  - Tested: `manguebyte-ui`'s `tests/state_controls.rs` and
    `tests/audio_settings.rs` (requests, a model whose devices change,
    a pick kept across a new model, the keyboard, assistive technology,
    a floating panel), goldens `audio-settings` dark and light at 1x and
    2x; `manguebyte-gui`'s `tests/audio_settings.rs` on the headless
    device backend (a pick reaching the standalone and its report coming
    back, MIDI ports, hot-plug, an effect's input). Limits: TECH_DEBT
    115.
  - The MIDI output port, for a plugin that sends notes: a "MIDI output"
    combo box of "None" and the output ports, after the MIDI inputs,
    shown when `AudioSettingsModel::show_midi_output` (from
    `Plugin::NOTE_OUTPUT` in the glue); the model gains `midi_outputs`,
    `midi_output` and `show_midi_output`, the requests
    `AudioSettingsRequest::MidiOutput`, which `apply` carries out with
    `Standalone::set_midi_output`, and `model_from` a `show_midi_output`
    argument. A port that went away shows "No port". Tested: the
    requests, a port gone, the section hidden for a plugin that sends no
    notes; a pick reaching a standalone on the headless backend; goldens
    `audio-settings-midi-output` dark and light at 1x.
- An application window shows its program's icon on Win32: the icon
  resource 1 of the executable, at the system's large and small sizes
  (`WM_SETICON`), in the title bar and the taskbar; a program with no
  such icon keeps the system's default. Tested in
  `manguebyte-window`'s `tests/win32_app.rs` with a system module that
  has one: each size its own image at the size asked for, loaded once for
  all windows (not `LR_SHARED`, which finds the first image cached for the
  name whatever the size).
- A widget can change the theme of the whole interface while it runs:
  `UpdateCx::set_theme` measures and paints every widget again in the new
  theme in the same frame, as `Root::set_theme` does, in a plugin's editor
  and an application's window alike, so a program can offer a light and a
  dark look without making its window again. Asking for the theme in use
  draws nothing. Tested in `manguebyte-ui`'s `tests/damage.rs` (the whole
  window drawn once in the new colours, the same as a fresh render, and
  back) and a doctest.
- Timers of an application ([ADR 0024](docs/adr/0024-application-timers.md)):
  `App::set_timer(id, period_ms, tick)` calls `tick(&App)` on the
  application's thread about every `period_ms`, whether or not a window
  is shown, for work that is the program's (following the audio devices
  with `manguebyte_gui::audio_settings::sync`, whose example now uses
  it); `kill_timer` and `timers` stop and list them. On Win32 they are
  thread timers with a timer procedure, so they tick in `App::run` and in
  the system's modal loops; a tick that comes while its own call runs is
  dropped, late ones are not made up, a call may set or kill any timer,
  its own included, and a panicking call is caught and its timer killed.
  `HeadlessApp::fire_timers` and `timers` drive them in tests. Tested:
  `manguebyte-window`'s `tests/app.rs` (setting, replacing, killing,
  order, re-entrance, drops that reach the timers, the loop, the
  application going) and `tests/win32_app.rs` (real thread timers, a
  loop that is not the application's, a panicking call, no tick after
  the application goes). Limits: TECH_DEBT 117.

### Breaking

- `manguebyte_ui::Shown` has a new variant, `First`, so a `match` on it
  with no wildcard arm no longer compiles.
- Device settings for a standalone plugin ([ADR 0021](docs/adr/0021-standalone-device-settings.md)):
  `StandaloneOptions` loses `output` and `open_midi_inputs`, which are
  now in `StandaloneOptions::settings` (`sample_rate`, `buffer_size`,
  `output_channels`, `midi_inputs: MidiInputs::NONE`), gains
  `rate_policy`, and is no longer `Copy`. MIDI input ports that cannot
  be opened are fallbacks in `Standalone::report` instead of entries in
  `midi_problems`, which keeps the MIDI output's. With no output device
  `Standalone::start` succeeds and waits for one instead of returning an
  error, and `device_name` is then empty. A plugin's rate follows the
  device's, so it can be prepared again while it runs.
- The MIDI output port of a standalone plugin
  ([ADR 0023](docs/adr/0023-standalone-midi-output.md)):
  `Standalone::start_on` loses its `midi_output` argument, the port being
  in the options' settings; `StandaloneSettings` gains `midi_output` and
  `midi_output_mpe`, `SettingsReport` `midi_output` and
  `SettingsChoices` `midi_outputs`, which struct literals must add;
  `midi_problems`
  holds the reasons of the output's fallbacks as `MidiError::Connect`.
  `DeviceManager::send_midi` and `send_midi_packet` leave out a note-off
  for a note the port is not playing, and `send_midi_packet` sends a
  port that speaks MIDI 2.0 the packet unchanged instead of MIDI 1.0
  bytes.
- In `manguebyte-ui`: an Escape the focused widget does not use now
  goes to the widgets containing it, innermost first, before it is left
  to the host (a floating panel closes on it). `Root::scene` lists the
  widgets in drawing order, which is tree order unless widgets float.
- Auxiliary output buses ([ADR 0017](docs/adr/0017-auxiliary-output-buses.md)):
  `manguebyte_lv2::PortRole` gains `AuxOutput { bus, channel }`, so an
  exhaustive match on it must name it; `StandaloneOptions` gains
  `aux_channels`, and `manguebyte_host::lv2::Lv2PluginInfo` and
  `PortInfo` gain `port_groups` and `group`, so struct literals of them
  must name the new fields (`..Default::default()` for the options);
  `AuPlugin::audio_outputs` lists every output element of a unit, not
  only element 0. Plugins that declare no buses, and code that only calls
  the `Plugin` trait, are unchanged.

- In `manguebyte-ui`: `Frame` gains `access`, so a struct literal of it
  must name it. A `Label::from_state` whose state is set to the same
  text again no longer lays out again.

- In `manguebyte-ui`: Control+Tab no longer moves the focus as Tab does;
  a Control+Tab the focused widget does not use goes to the widgets
  containing it (tabs change page with it) and is otherwise left to the
  host.

- In `manguebyte-ui`'s theme (ADR 0011): `Palette`'s fields are new.
  The old `text_muted` is `text_secondary` (and `text_muted` is now a
  third, fainter level), `meter` and `meter_warning` are `success` and
  `danger`, `surface` is the cards' surface with `raised` and `overlay`
  above it, and `track`, `focus` and `thumb` have new colours (the track
  and focus are translucent). `Corners` is a scale: `small`, `medium`
  and `large` became `sm`, `md` and `xl`, with `lg` and `full` added.
  `Sizes` lost `spacing` and `padding` to the new `Spacing` and gained
  `focus_gap`; `list_row` is 32. `Theme` gained `elevation`, `spacing`
  and `motion`, and `Typography` `heading`, `caption` and `chip`, so
  struct literals of them must name the new fields. `Zone` gained `hue`
  and `RowCx` a hover. Every default colour and size changed, and the
  focus ring no longer shows after a press.
- In `manguebyte-ui`: `Arrange` has two new variants, `Adaptive` and
  `Scroll`, so a `match` on it without a wildcard arm needs arms for
  them; `AccessState` gains `selected`, `AccessEntry` and
  `testing::Found` gain `item`, and `Sizes` gains `scroll_bar`,
  `scroll_line` and `list_row`, so struct literals of them must name the
  new fields. The new `Widget` methods have defaults.
- `AudioBuffer::apply_gain_ramp` works the gain of frame `i` out as
  `start + step * i` instead of adding `step` frame after frame, so a ramp
  no longer drifts on a long block, and its samples can differ in the last
  bits. `AudioBuffer::rms` sums the squares in the fixed order of
  `vector::sum_of_squares` and can differ in the last bits; the peak of a
  buffer holding a NaN is the canonical NaN. `ConvolutionEngine`'s direct
  head adds its taps in another order (see DSP above), which also changes
  the last bits.

- `EventKind` has a new variant, `NoteParamValue`, and `ParamFlags` a new
  field, `per_note`: a `match` on `EventKind` without a wildcard arm needs
  an arm for it, and a `ParamFlags` struct literal must name it or end
  with `..ParamFlags::default()`. `ParamDescription::to_json` writes
  `"per_note":true` in the flags of a parameter that has it.
- Every CLAP audio port now has the `CLAP_AUDIO_PORT_SUPPORTS_64BITS` flag,
  and a VST 3 plugin whose `LAYOUTS` include its layout without the
  sidechain runs without one until the host switches the sidechain bus on
  with `activateBus`, which is when VST 3 hosts route something to it. A
  plugin that lists only `LAYOUT`, the default, behaves as before.
- `Transport` has three new public fields, `position_seconds`,
  `bar_number` and `tempo_increment`. A struct literal that names every
  field must name them too, or end with `..Transport::STOPPED`.
  `Transport::advance` moves the first two on.
- `Harness::with_tempo` panics on a tempo that is not positive and finite,
  where it used to report it as it was, and `Harness::new` on such a sample
  rate. The harness's transport now comes from a clock: its beats are
  worked out from the frame instead of added up block by block, which can
  differ in the last bits, and it gives the three new fields.
- `manguebyte_sampler::Control` is no longer `Copy` or `Eq`: it holds the
  `set_ccN` values and `label_ccN` names in two new fields, so a struct
  literal of it must name them or end with `..Control::default()`.
  `Region` gains the filter and modulation fields (it is
  `#[non_exhaustive]` already).

### Devices

- MIDI 2.0 through the systems' own Universal MIDI Packet output (issue
  #1). Every change is additive, and MIDI 1.0 stays the default.
  - `MidiProtocol::Midi2`, and `MidiOutput::open_with_protocol(id,
    MidiProtocol::Midi2)`, which opens a port through the system's UMP
    output when the system has one and the port speaks MIDI 2.0, and
    sends every packet unchanged: a MIDI 2.0 note with its 16-bit
    velocity, its attribute and its per-note controllers reaches the
    port as it left the plugin. Anywhere else the port is opened as
    `MidiOutput::open` opens it, with MIDI 1.0 bytes and the default
    translation, and `MidiOutput::fallback` says why
    (`ProtocolFallback`: not asked for, the port speaks MIDI 1.0, the
    system cannot, or the UMP connection failed).
  - `midi_output_ports_with_protocols` lists every output port with the
    protocol it would speak and why; `ump_output_backend` names the
    system's UMP output or says why there is none.
  - **macOS and iOS:** CoreMIDI's `MIDISendEventList` with event lists in
    `kMIDIProtocol_2_0`, to destinations whose `kMIDIPropertyProtocolID`
    is MIDI 2.0 (macOS 11, iOS 14).
  - **Linux:** the ALSA sequencer's UMP events, from a client in the MIDI
    2.0 protocol to a port of a MIDI 2.0 client (alsa-lib 1.2.10, Linux
    6.5).
  - **Windows:** MIDI 1.0 through WinMM, as before. Windows MIDI
    Services' API is a WinRT component the `windows` crate does not
    project (see TECH_DEBT 90); `ump_output_backend` says whether its
    service and its App SDK runtime are installed.
  - Both libraries are opened at run time, so a program built with this
    runs on an older system and speaks MIDI 1.0 there, saying what is
    missing.
  - The output thread (`MidiOutput::spawn`) hands a MIDI 2.0 port its
    packets unchanged, and the packets due at one wake-up go to the
    system in one call; the audio thread's side, `midi_output_queue`,
    is unchanged and still does not allocate (`tests/realtime.rs`). On a
    MIDI 2.0 port, `send`, `send_system` and `send_raw` send packets on
    group 0: MIDI-CI replies go out as 7-bit system exclusive packets.
  - `manguebyte-ump-io`, a new crate for the foreign calls, which the
    device crate, which forbids `unsafe`, cannot make: CoreMIDI's
    `MIDIEventList` and the sequencer's `snd_seq_ump_event_t` laid out in
    Rust and tested on every system, and the calls themselves, looked up
    with `dlopen` and `dlsym`. Its only dependency is `libc`, already in
    the tree.
  - The example `midi2_output` lists the output ports with their protocol
    and, only with `--send <port id>`, sends one a short, quiet note. CI
    sends a MIDI 2.0 note with a per-note controller to a UMP endpoint of
    its own on macOS (a CoreMIDI virtual destination) and, where the
    runner has the sequencer, on Linux, and checks that every word
    arrives.
  - Limits: TECH_DEBT 82 and 90.
- `DeviceManager::preview` works out what a setup would open (devices,
  their settings, MIDI ports and fallbacks) without opening or changing
  anything, and `DeviceManager::apply_with_format` applies a setup and
  gives a callback started with `start_engine` a new format: the running
  device fades out and stops, the callback is released and prepared
  again, and the new devices fade in, reported as a gap. The standalone
  runner follows a device to another sample rate with them
  ([ADR 0021](docs/adr/0021-standalone-device-settings.md)).
- `DeviceManager::midi_output_transmitter` makes a wait-free queue from
  the audio thread to the manager's own MIDI output port and starts the
  thread that sends it, each packet when it is due, to the port open
  then: `set_midi_output`, `apply` and `follow` can change the port while
  the audio thread sends. A port that is changed or closed is sent a
  note-off for every note it plays and has its sustain pedals lifted
  first, and a note-off for a note the open port is not playing is not
  sent (`midi_output_notes_ended`, `midi_output_errors`,
  `midi_output_protocol`, `is_sending_midi`). Following a MIDI port
  event reports the setup's MIDI fallbacks, such as an output port that
  went away. `MockBackend::hold_midi_output` makes the headless output
  ports hang, which tests that the audio goes on meanwhile
  ([ADR 0023](docs/adr/0023-standalone-midi-output.md)).

## [0.1.0] - 2026-10-19

The first release on crates.io: 25 crates, `manguebyte-pro-io` under the
GPLv3 and every other one under MIT or Apache-2.0. `cargo mangue new` writes
a crate that depends on this release from crates.io; `--manguebyte-git`
follows the repository instead, and `--manguebyte-path` a checkout.

### Plugins

- Aratu Bridge (`plugins/aratu-bridge`), an example CLAP, VST 3 and Audio
  Unit instrument: share the music, not the audio. An Aratu page sends it
  over a WebSocket on 127.0.0.1 what it sends its own engine (control
  calls, event records with a beat for a frame, SFZ files as bytes), and
  the plugin renders them with `manguebyte-web`'s engine in the DAW, on
  the DAW's device and in time with its transport: tempo changes, loops
  going round inside a block (with the next lap sent ahead), jumps and
  stops, sorted out by epochs. The handshake checks the Origin against an
  allow-list, the Host and a subprotocol; messages are limited in size;
  WebSocket, SHA-1 and base 64 are written from RFC 6455, 3174 and 4648.
  The protocol is `docs/ARATU_BRIDGE.md`. A session sent over a real
  socket renders bit for bit as the engine renders it alone, through
  `Harness` in several block patterns and hosted as a CLAP
  (`manguebyte-host/tests/clap_aratu_bridge.rs`); `process` never touches
  the heap while a page sends everything it can. Tried by hand as a CLAP
  in REAPER 7.82 on Windows, with a Chromium page on `http://127.0.0.1`:
  the page sent 44 events and the plugin applied 44, none late or
  dropped, following REAPER's tempo. Limits: TECH_DEBT 84.
- `SamplerLoader::load_boxed` and `take_retired` hand instruments made
  on another thread to a sampler, and back, without allocating or
  freeing on the thread the loader is on.
- Plugins send notes, expressions and MIDI out. A plugin that sets
  `Plugin::NOTE_OUTPUT` writes, from the new `process_with_output`
  (whose default calls `process`), into an `output::OutputBuffer` with
  room set aside: notes, chokes and per-note expressions as the framework
  has them, any MIDI 2.0 channel voice message (per-note controllers,
  attributes, per-note management, 16- and 32-bit values) and MIDI 1.0.
  `output::OutputTranslator` writes it as MIDI 2.0 packets, as MIDI 1.0
  by the default translation, or as MPE, the inverse of how `NoteInput`
  reads them, and a note number an expression shaped is detached and
  reset before its next note; `output::NoteIds` finds notes named by id
  alone. `Harness::take_output` keeps what a plugin sent on the
  timeline. `manguebyte-clap` offers an output note port and sends
  CLAP's own notes and note expressions, `CLAP_EVENT_MIDI2` where the
  host takes MIDI 2.0 and `CLAP_EVENT_MIDI` otherwise, or MIDI 2.0, MPE
  or MIDI 1.0 to a host without CLAP's dialect. `manguebyte-vst3` offers
  an output event bus with note on and off, polyphonic pressure, note
  expression values and `LegacyMIDICCOutEvent` for channel messages.
  `manguebyte-standalone` sends to a MIDI output port
  (`Standalone::start_with_midi_output`, `Engine::with_midi_output`), as
  MIDI 1.0 or MPE. All of it is tested for heap use, and against the
  framework's own input; LV2 has no output yet.
- MPE and MIDI 2.0 reach plugins as per-note events in every format,
  through the plugin's `NoteInput`. `manguebyte-clap` offers the MPE and
  MIDI 2.0 note dialects beside CLAP and MIDI and reads
  `CLAP_EVENT_MIDI2` packets; a phrase played as CLAP notes and
  expressions, as MPE and as MIDI 2.0 gives the same output.
  `manguebyte-vst3` reads notes on the channels of a zone keeping the
  host's note ids, and puts the host's parameter changes and events in
  time order before reading them, so a member channel's bend lands before
  the note after it. `manguebyte-lv2` reads its MIDI atoms the same way.
  The CLAP, VST 3 and LV2 wrappers forget the notes they followed when
  the plugin is reset or deactivated.
- `manguebyte-clap`: native CLAP support. `export_clap!(MyPlugin)` turns a
  `Plugin` into a CLAP plugin with audio and note ports, sample-accurate
  events, parameters, state and latency. The example plugin passes the CLAP
  project's validator, which runs in CI.
- `manguebyte-vst3`: native VST 3 support. `export_vst3!(MyPlugin)` turns
  the same `Plugin` into a VST 3 plugin: audio, sidechain and event buses;
  every point of every automation queue on its frame; notes with ids,
  tuning, polyphonic pressure and note expression; MIDI controllers, channel
  pressure and pitch bend through hidden parameters; units; state; latency.
  The class id is derived from the plugin's text id and is the same on every
  platform. The example plugin passes all 537 tests of Steinberg's validator
  in its extensive mode, which runs in CI on Windows, Linux and macOS, and
  the wrapper's own tests run under Miri.
- `scripts/bundle-vst3.sh` builds a `.vst3` bundle.
- `manguebyte-lv2`: LV2 support. `export_lv2!(MyPlugin)` defines
  `lv2_descriptor` for the same `Plugin`, and `bundle_files::<MyPlugin>`
  gives the text of the bundle's `manifest.ttl` and of the plugin's own
  Turtle file. The
  plugin's URI is `urn:manguebyte:` followed by its id. Audio ports, with
  the sidechain marked `lv2:isSideChain`; one control port per parameter,
  in the parameter's own unit and range, whose changes become parameter
  events on frame 0; an atom input carrying MIDI, each message on its
  frame, and `time:Position`; an atom `notify` output, written empty; a
  latency port; state through `state:interface`. `run` never allocates
  (checked with the counting allocator) and flushes subnormal numbers; a
  panic inside the plugin leaves a silent block, and the next block gives
  the plugin every parameter's value again. Tested in process through the
  real C descriptor, acting as a host. `cargo mangue bundle --format lv2`
  writes the bundle (below), and CI loads the example plugins' bundles
  with lilv's `lv2ls` and `lv2info`; `lv2lint`, which the Ubuntu archive
  does not carry, has not read them, and no LV2 host has run a plugin yet.
  `export_lv2!` also defines a hidden function at the crate root,
  `__manguebyte_lv2_bundle_files`, through which `cargo mangue` gets the
  Turtle files.
  - Transport: a block is cut at each `time:Position` inside it, and the
    transport moves on by itself between positions. LV2 counts beats in
    `time:beatUnit` notes and the framework in quarter notes, so tempo and
    positions are converted. The start of the bar is `time:beat` minus
    `time:barBeat` when the host gives both, and `time:bar` times
    `time:beatsPerBar` only when it does not give the running beat. A
    position stamped past the end of a block is moved back by the
    difference, at its own speed and tempo, and holds from the start of the
    next block. A value that does not come out finite is passed on as
    unknown.
  - Turtle: a parameter with whole-number steps over a whole-number range
    is an `lv2:integer` port (`lv2:toggled` for a switch), and its values
    are listed as scale points with `lv2:enumeration` only when they have
    names, as a choice's options do; any other stepped parameter gets
    `pprops:rangeSteps`, the number of values it can take.
  - Versions: LV2 gives `lv2:minorVersion` 0 to experimental plugins and
    odd numbers to development versions, so a semantic version is not
    copied across. `lv2:minorVersion` is 2 × (1000 × major + minor) + 2 and
    `lv2:microVersion` is 2 × patch + 2, or 2 × patch + 1 for a pre-release:
    a release is never marked experimental or in development, and versions
    keep their order. `0.1.0` becomes 4 and 2. The URI does not change
    with the major version.
- `manguebyte-au`: Audio Units (version 2) for macOS. `export_au!(MyPlugin)`
  exports `ManguebyteAudioUnitFactory`, which hands a host an
  `AudioComponentPlugInInterface` for the same `Plugin`, through the plain
  C AudioUnit interface declared by hand from Apple's headers. The type is
  `aumu` for an instrument, `aufx` for an effect and `aumf` for a note
  effect; the subtype and manufacturer are hashed from the plugin's id
  (`subtype_code`, `manufacturer_code`), and are the same on every machine.
  Fixed elements (main input, sidechain, output) in 32-bit float with one
  buffer per channel at any sample rate; input pulled from the render
  callback or the connection the host set; parameters with their units,
  value strings and text both ways; `ScheduleParameters` and
  `MusicDeviceMIDIEvent` (and `StartNote`, `StopNote`) on their frames; the transport from the host's
  callbacks; `ClassInfo` holding the codes, the present preset's name and
  the state text; the present preset (`PresentPreset` and the deprecated
  `CurrentPreset`, -1 and "Untitled" until the host sets one); latency,
  tail, maximum frames per slice, channel layouts, bypass for effects,
  property listeners and render notifications. Render allocates nothing
  and never waits. The wrapper builds on every system: elsewhere than
  macOS a stand-in for the few CoreFoundation calls it makes lets
  `tests/abi.rs` act as a host through the factory, with test plugins
  that sound the same as with no host, bit for bit, and no CoreFoundation
  object leaked. `info_plist` writes the bundle's `Info.plist`, which
  `export_au!` makes available to `cargo mangue` through a hidden
  `__manguebyte_au_info_plist`. Both example plugins export an AU. A
  macOS CI job runs the wrapper's tests against the system's
  CoreFoundation, installs both examples as components and runs Apple's
  `auval` on them, which both pass. No DAW has loaded them yet.
- `cargo mangue bundle --format au` writes `Name.component` on macOS (the
  library, `PkgInfo`, and the `Info.plist` from the plugin's code through a
  small program, as for LV2's Turtle files), signed ad hoc; it is refused
  for Windows and Linux. `install --format au` copies it to
  `~/Library/Audio/Plug-Ins/Components` (`/Library/...` with `--system`),
  and `validate --format au` runs `auval -v` with the codes the bundle
  names, judging its last word. The facade has an `au` feature.
- `manguebyte-plugin`: the `Plugin` trait every format wraps; `Harness`,
  which runs a plugin in a unit test with scheduled notes and automation;
  `ParamWatcher`, which turns parameter changes made outside the host into
  events; plugin state as text.
- `plugins/pluck`: an example 16-voice instrument, and
  `scripts/bundle-clap.sh` to build it into a `.clap`.
- `plugins/duck`: an example effect, a sidechain ducker with a bypass that
  does not click. Both examples are validated as CLAP and as VST 3 in CI,
  and both are exported as LV2 too.
- Plugins declare the MIDI controllers they listen to:
  `Plugin::MIDI_CONTROLLERS`, a `MidiControllers` set built in a const
  (`NONE`, `MUSICAL`, the default, `ALL`, `list`, `with`, `without`,
  `per_channel`, `contains`, `wants` and more) of `MidiController`s (a
  control change, made with `MidiController::control(n)`, which refuses a
  number above 127, or `CHANNEL_PRESSURE` and `PITCH_BEND`). `MUSICAL` is
  pitch bend, channel pressure and CC 1, 2, 7, 10, 11, 64, 66, 67, 120, 121
  and 123. The VST 3 wrapper exposes only those: one hidden parameter for
  each, shared by every channel, so a VST 3 instrument shows 13 hidden
  parameters by default instead of 2,080 (Mangue Pluck shows 6 + 13). A
  move of a shared controller reaches the plugin on all 16 channels, one
  message per channel in order, so that `Synth` applies it to notes on any
  channel; `per_channel()` gives each channel parameters of its own and
  keeps channels apart. The ids of channels 2 to 16 are gone unless a
  plugin asks for them, and a NaN point on a controller parameter is
  dropped. CLAP is not affected.
- VST 3: the view shows the editor with `OpenEditor::set_visible(true)`
  once `attached` has succeeded, since VST 3 has no call that shows a view,
  and hides it with `set_visible(false)` at the start of `removed`.
- Mangue Duck has an editor: a title, the Bypass switch, knobs for
  Threshold, Depth, Attack and Release showing their values in the
  parameters' own words, and a Reduction meter from 0 to 40 dB, in a fixed
  layout of 440 by 210 logical pixels. The processor feeds the meter
  through a `ReductionMeter` (`Duck::reduction_meter`), written without
  allocating once per block; `editor()` takes it, and the meter falls to 0
  dB once nothing has been published for `METER_HOLD` (500 ms). A sample
  of the sidechain that is not finite counts as silence, where one
  infinite sample used to stop the ducking until a reset.
- Mangue Pluck has an editor with a knob for each of its six parameters
  (520 by 160). It is now in tune while its filter closes, within 0.15 cent
  at the settings its tests measure, by following the filter's phase with
  the new `StateVariableFilter::phase_response`; it never had the
  Karplus-Strong delay its documentation once spoke of. Its output stays
  under -1 dBFS with every parameter at its maximum: a resonance
  compensation, a trimmed reverb, a share of the headroom per voice, a
  soft knee from -3 dBFS (`OUTPUT_KNEE_DB`) and a limiter at -1 dBFS
  (`OUTPUT_CEILING_DB`) with no latency, so nothing comes out flat at the
  ceiling. The reverb's blend and the level follow their events on the
  exact frame, so renders are identical bit for bit whatever the blocks and
  after any reset. The default level is now -4 dB (`DEFAULT_LEVEL_DB`), up
  from -12 dB: with the new headroom a note at -12 dB had become about 12
  dB quieter than before, and at -4 dB a chord of three or four notes
  around middle C peaks at about -6 dBFS. NaN and extreme values in note
  expressions, cutoff modulation and the pitch wheel are guarded against.
- Both example plugins read every parameter event through
  `Param::stored_plain`: a NaN is ignored and a value out of range is held
  to the range.
- A test loads both example plugins' libraries into one process on
  Windows, opens both editors in real windows through the CLAP `gui`
  extension, reads their pixels back, fuzzes the `gui` calls and unloads
  the libraries in either order, leaving no window, GDI object or window
  class behind (ADR 0007, item 8).
- The facade crate has the features `lv2`, `gui` (re-exporting
  `manguebyte-gui` as `gui` and `manguebyte-ui` as `ui`) and `sampler`,
  and its prelude has `Convolution` and its engine, loader, routing and
  settings, `FirFilter`, `FirMode`, `Expander`, `KeySource`, `Wavetable`,
  `WavetableOscillator` and `split_at_events_with`.
- `Harness::process_with_sidechain` feeds an effect's sidechain in a test.
- CLAP: the `gui`, `timer-support` and `posix-fd-support` extensions for
  plugins with an editor, embedded windows only. Gestures reach the host as
  gesture events from `process` and from `params.flush`, which now writes
  its output list; when the host is not processing, an edit asks it for a
  flush. Events the host's list refuses are sent again. Every `gui` call is
  safe in any order, including from inside the editor's own calls.
- VST 3: the `IComponentHandler` the host gives is kept and used for edits
  (`beginEdit`, `performEdit` with the value the control set, `endEdit`, on
  the main thread). `createView` returns an `IPlugView` with content scale
  for plugins with an editor, keeps the `IPlugFrame` for resizing and uses
  the host's `IRunLoop` for timers. A view outliving its plugin, attached
  twice or removed without being attached does nothing harmful.
- Fixed: an edit that the interface stored while a block was being prepared
  could be undone by that block, in the CLAP and VST 3 wrappers and in the
  standalone engine.
- `cargo mangue`, the command-line tool: `new` writes a plugin crate from a
  template (instrument or effect) that builds and tests as it is; `bundle`
  builds a package and writes its `.clap` and `.vst3` with the right layout
  for the platform, finding the library from cargo's own output, with
  universal binaries and an ad-hoc signature on macOS; `install` and
  `uninstall` use the per-user plugin folders; `validate` runs both
  formats' validators and fails on any failed test. Bundle layouts are pure
  functions, tested for every platform on any machine. The two example
  plugins declare their names in `[package.metadata.manguebyte]`.
- `cargo mangue bundle --format lv2` writes `<Name>.lv2`: the library
  (`Name.dll`, `Name.so` or `Name.dylib`, one universal binary on macOS,
  where the library is signed ad hoc) and the Turtle files. Only the
  plugin's code can describe it, so the tool writes, builds and runs a
  small program against the plugin's crate, in the plugin's target folder
  with its profile, its features and a copy of its workspace's
  `Cargo.lock`; the crate must invoke `export_lv2!` at its root and have
  the `rlib` type. LV2 is bundled only when asked for (`Format::DEFAULT`
  is CLAP and VST 3); `--all-features` is refused for it. `install` and
  `uninstall` know LV2's folders, and `validate`, which has no LV2
  validator, refuses LV2. New crates from `cargo mangue new` enable the
  facade's `lv2` feature and export LV2 too.

### User interface

Phase 1 of [ADR 0007](docs/adr/0007-user-interface-layer.md), up to its
item 8. Windows exist on Win32 only; everything else is tested without a
display, and no editor has been opened inside a real host yet.

- `manguebyte_plugin::editor`: the editor contract. `Plugin::editor` returns
  an optional `EditorSpec`, which is `Send + Sync + 'static`, so it cannot
  hold the processor, a borrow, an `Rc` or a raw pointer (compile-fail tests
  prove each). An open editor is `!Send` and closes when dropped. Editors
  reach the host through an `EditorContext` that the wrapper cuts off when
  the editor closes: open gestures are ended, timers and descriptor watches
  cancelled, and every clone does nothing from then on. `Gesture` is the
  only way an edit reaches the host: begin, set, end, and cancel to restore
  the starting value; gestures on one parameter from several places collapse
  into one. `Resize` rules with a pure `fit`, `ParentWindow`, key events,
  main-thread wakes, and test doubles (`RecordingEditorHost`, `ManualLoop`).
  `Harness::editor` exposes a plugin's editor in tests.
- `manguebyte-gfx`: scenes recorded as display lists (rectangles, rounded
  rectangles, circles, arcs and paths, filled or stroked, with solid colour,
  linear and radial gradients, images, clips, transforms and opacity layers,
  and a columns primitive for meters and spectra), an exact text dump of a
  scene, PNG reading and writing, and a CPU rasteriser behind a private seam
  on `tiny-skia`. A repaint limited to damage rectangles is identical to a
  full repaint, bit for bit, and leaves every other pixel untouched. Text:
  `TextStyle` (size, weight, optical size, tabular figures), `TextLayout`
  (line breaking, alignment, ellipsis, caret positions) and a bounded glyph
  cache, using an embedded subset of Inter (`TYPEFACE_LICENCE` carries its
  OFL text). Golden images and dumps, fuzzing and a benchmark.
- `manguebyte-ui`: a retained widget tree whose views are plain functions;
  values are sources polled once per frame, with no listeners; a layout of
  its own (row, column, stack, padding, spacing, weights, limits); theme
  tokens; label, knob, slider, toggle, meter and canvas widgets; parameter
  edits made only through `Gesture`, showing the value being sent while a
  gesture is open; an accessibility model whose method every widget must
  implement; damage tracking, so a steady interface repaints nothing and
  touches no memory; and a harness that finds widgets by role and name and
  drives them with pointer, wheel and keys on a clock the test controls.
- `manguebyte-window`: platform windows. `Window::open` makes a child of the
  host's window, on Win32 so far; `Window::headless` makes a window with no
  system window behind it, on every system, which a test drives through a
  `Headless` controller. A `WindowHandler` receives `Event`s on the
  window's thread: paint with its damage, pointer down, move, up, leave and
  cancel, wheel turns in lines, keys with their modifiers and a repeat
  flag, text, focus, resizes, scale changes, timers and closing. A window
  presents a premultiplied pixmap through a back buffer of its own,
  converting and copying only the damaged rectangles, and answers an
  expose from that buffer without asking the handler. The two backends
  share the damage, back buffer, pointer, timer and dispatch code.
  - Win32: a `WS_CHILD` window presenting with `SetDIBitsToDevice`; the
    pointer captured from the first button down to the last button up;
    timers owned by the window. A message that arrives while the handler
    runs waits and is delivered after it returns, so the handler is never
    re-entered; while it waits, repeated timer ticks, pointer moves and
    paints are merged, at most `MAX_QUEUED` (1024) events wait, and
    `Window::dropped_events` counts any beyond that. Keys, characters and
    wheel turns the handler declines go on to the parent window; Tab, Enter
    and Escape are left to a host's dialog unless
    `Window::set_wants_all_keys(true)` asks for them. A parent window owned
    by another process is refused. The class, hook, thread and DPI rules
    of ADR 0007 are kept and recorded there.
  - The `testing` feature adds `win32::testing`: test parent windows,
    message injection, message loops and pixel read-back. `ReadBack::Screen`
    reads the pixels on the window's surface; `ReadBack::PrintClient` only
    checks the `WM_PRINTCLIENT` answer. A pixel test fails when the session
    cannot read windows back, unless `MANGUEBYTE_WINDOW_SKIP_READ_BACK` is
    set, which CI never does.
  - `examples/probe.rs` presents a known pattern and reads it back: it
    exits 0 on `PASS` (or `SKIP` on a system with no window backend yet),
    1 on `FAIL` and 2 on `CANNOT`, when the session cannot read windows
    back. CI runs it on Windows.
- `manguebyte-gui`: the glue between the plugin wrappers and the widgets.
  `Editor` is an `EditorSpec` made from a size in logical pixels, resize
  rules, an optional theme and a function that builds the view; a plugin
  returns it from `Plugin::editor`. Opened, it makes a `manguebyte-window`
  child of the host's window (Win32 only; other parents are refused with
  `EditorError::Unsupported`), builds a `Root` on the wrapper's
  `EditorContext`, sends it the window's input in logical pixels, and runs
  a frame about every 16 ms (`FRAME_PERIOD_MS`) from a timer the window
  owns while the editor is visible. A frame where nothing changed polls the
  parameters and sources and then lays out, draws and presents nothing;
  the timer is stopped while the editor is hidden. A hidden editor only
  takes note of new sizes and scales, and draws them once when shown; a
  new scale and the size the host grants for it are drawn in one frame. No
  size the editor opens at, accepts or asks for is larger than
  `manguebyte_ui::MAX_BUFFER_SIDE` device pixels a side. An interface that
  panics while it handles an event or draws is dropped at once, which ends
  its gestures and calls `EditorContext::closed`. An editor opens hidden,
  with no frame timer, and starts when the host shows it through
  `OpenEditor::set_visible`: CLAP's `show`, or the VST 3 view once
  `attached` has succeeded.
  - The `headless` feature adds `Editor::on_headless_open` and
    `HeadlessEditor`, and only adds API: an editor opens headless only when
    it was given a hook, so `cargo test --workspace` leaves every other
    editor alone. Tests drive an editor with a headless hook end to end
    through the real CLAP interface and VST 3's COM interfaces, open and
    close it thousands of times while `process` runs under the counting
    allocator, fuzz the hosts' calls, and compare it with golden images at
    scales 1 and 2. On Windows, a test embeds it in a real window and reads
    its pixels back.
- Text entry. `manguebyte-ui` has `text_field`, one line of text kept in a
  `State<String>`: a caret and a selection, by the pointer (click, drag,
  double and triple click, Shift) and by keys (arrows by cluster, and by
  word with Control or Option; Home, End, Backspace, Delete, Control with
  A, C, X and V, and the Insert forms), with a filter hook for characters,
  a validation hook for the text, a bounded length, Enter to take the edit,
  Escape to throw it away and losing the focus to take it. Knobs and
  sliders open their value to be typed on a double click or Enter, read by
  the parameter's own parser (`ParamHandle::parse`) and sent as one
  gesture, or not at all if the text was left as it was; a click with Alt,
  Control or Command now puts the default back,
  which a double click used to. Typed characters arrive as `Event::Text`,
  in the person's layout; input methods have a protocol of their own
  (`Event::Composition`), which the widgets follow and no backend sends
  yet. Copy and paste go through a `Clipboard` the root is given, a
  `MemoryClipboard` unless it is given another. Widgets hear focus changes
  (`Widget::focus_changed`) and give their caret (`Widget::caret`); the
  root says when the focused widget takes text (`Root::wants_text`), and
  uses the release of every key whose press it used. Accessibility: the
  `TextInput` role and an editable state, and `assert_accessible` checks
  text inputs and the contrast of text on the selection.
- `manguebyte-window` has the clipboard (`Window::clipboard`, the system's
  Unicode text on Win32, opened per call; one of the window's own when
  headless, read and filled through `Headless`), `take_focus`, and
  `set_text_caret`: on Win32 a hidden system caret, made only while the
  window has the keyboard, and the input method asked to compose there
  and list its candidates below. Typed text from input methods arrives as
  the system turns it into `WM_CHAR`. The `testing` feature adds
  `system_caret`, `composition_window` and `HeldKeys`, which holds keys in
  the thread's keyboard state.
- `manguebyte-gui` gives typed text to the interface, the window's
  clipboard to its root, and the caret to the window. While the interface
  takes text the window asks a host's dialog for every key, and the editor
  takes the keyboard when typing starts while the host has it. Keys a
  VST 3 host delivers through `onKeyDown` type their characters too, and a
  keystroke that arrives both through the host and through the window
  before the next frame is taken once. The crate documents what each
  format does about the keyboard on Win32.
- Popup menus and a combo box. A widget opens a `Menu` of `MenuItem`s
  (choices with ids, check marks, disabled items, separators and submenus)
  with `EventCx::open_menu`, below or above itself as there is room and at
  least as wide, or with `EventCx::open_menu_at`, at a point; it hears the
  result as `Event::Menu` (`MenuEvent::Chosen` or `Closed`). Menus are
  drawn by the interface's own renderer over everything else, inside the
  editor's window, as ordinary widgets added after the interface's own;
  submenus open beside their item, on the left where the right has no
  room. The pointer hovers, clicks, and chooses by press, drag and
  release; a press outside closes every menu and does nothing else. Keys:
  Up, Down, Home, End, Enter, Space, Right and Left for submenus, Escape
  and Tab, and a typed letter to jump; every key is the menu's while one
  is open. The keyboard focus is on the highlighted item and comes back
  to the widget that had it. The window losing the keyboard closes them.
  `combo` lists a stepped parameter's values in its own words (at most
  `MAX_CHOICES`), the current one checked, and sends a choice as one
  gesture; Up and Down and the wheel step through the values while it is
  closed. Accessibility: the `ComboBox`, `Menu`, `MenuItem` and
  `Separator` roles, an expanded state, and `assert_accessible` checks
  combo boxes and text on the track colour that marks a menu's
  highlighted item. `layout::natural_size` gives a tree's natural size.
  `manguebyte-gui` asks a host's dialog for every key while a menu is open.
- Hover and tooltips. The widget under the pointer, while no button is
  held, is the hovered one: it hears it (`Widget::hover_changed`) and can
  draw it (`PaintCx::is_hovered`); `Root::hovered` says which it is, and
  `Event::PointerLeave` (from the window's own) ends it. A view given a
  `tooltip` shows it in a small panel below the pointer once the pointer
  has rested on the view, or on a widget inside it, for `TOOLTIP_DELAY`
  (500 ms) on the frame clock; it goes when the pointer leaves, and with a
  press, a key, a wheel turn, a menu or the window losing the keyboard,
  and after a press or a key comes back only once the pointer has been
  elsewhere. The text is also the view's description for assistive
  technology (`AccessNode::description`), shown or not, and a shown
  tooltip has the `Tooltip` role.
- Labels measure their text rounded up and a pixel more, as the controls
  do, so a label given just its natural width is no longer cut with an
  ellipsis.
- Breaking, in `manguebyte-ui`: `AccessState` gains `editable` and
  `expanded`, and `AccessNode` gains `description`, so building either
  with a struct literal needs the new fields (`AccessNode::new` and its
  `with_` methods are unchanged); a double click on a knob or a slider
  types a value instead of putting the default back.
- `Param::stored_plain` says what a parameter would store for a value,
  without storing it.

### Sampler

- `manguebyte-sampler`, a new crate: an SFZ player. `Sfz::parse` reads the
  `<control>`, `<global>`, `<master>`, `<group>` and `<region>` headers
  with inheritance, comments, `#define` and `#include` (through a sample
  source, with cycle, depth and count limits), `default_path`,
  `note_offset` and `octave_offset`; opcodes it does not play are kept and
  reported as warnings, out-of-range values are clamped with a warning, and
  unreadable text is an `SfzError` with its file and line. Inherited
  opcodes are shared, and the opcodes a region takes are capped
  (`sfz::MAX_REGION_OPCODES`).
- `Instrument::from_sfz` loads the samples through a `SampleSource`:
  `FileSource` for a folder, `MemorySource` for bytes handed over by a
  browser. They are decoded by `manguebyte-formats`; a WAV `smpl` chunk
  gives loop points and the root key, and `*sine` and `*silence` are
  generated.
- `Sampler` is a processor that takes its instrument whole from a
  `SamplerLoader` through the framework's swap pattern: notes already
  playing keep the old instrument, which goes back to the loader to be
  freed once its last note ends. Positions are fixed-point 32.32, so pitch
  is exact. Interpolation is a 32-tap windowed sinc whose kernel stretches
  to keep pitched-up samples from aliasing, or `Interpolation::Cubic`, the
  cheaper choice. Sample-accurate events, velocity layers, round robin,
  seeded random layers, release, first and legato triggers, `rt_decay`, all
  four loop modes with a precomputed crossfade, a DAHDSR envelope, choke
  groups, group polyphony and voice stealing that fades instead of
  cutting; the pitch wheel, the sustain pedal, all sound off, reset all
  controllers, all notes off, note chokes and per-note volume, pan and
  tuning. `SamplerVoice` plays an
  instrument as a `Voice` for `Synth`, with documented limits.
- It builds for `wasm32-unknown-unknown`. `examples/wasm_smoke.rs`, run in
  Node.js, plays notes with no host imports and measures their pitch
  within 0.0003 cents; `examples/sampler_bench.rs` and
  `examples/wasm_bench.rs` time it natively and in WebAssembly.
- `InstrumentBuilder` loads an instrument one sample at a time (`paths`,
  `load`, `finish`), for threads that may only work in short steps, and
  gives what `Instrument::load` gives. `Instrument::covers_key` says
  whether a key starts a region. `Sampler::release_all(shortest)` lets go
  of every note as all-notes-off would, but never faster than `shortest`
  (one-shots and short releases fade in a straight line instead), and
  `Sampler::fade_out_all(seconds)` fades every voice; both leave every key
  and pedal up. The windowed-sinc table is now made once per program and
  shared by every instrument, instead of once per instrument (a few
  milliseconds each); `prepare_tables` makes it ahead of time.

### Web

- Control calls in two halves, for an engine on a real-time thread:
  `DetachedPart`, `DetachedInstrument`, `DetachedStages` and `DetachedSfz`
  are made off the audio thread from the engine's configuration, and
  `Engine::attach_part`, `detach_part`, `swap_instrument`,
  `set_chain_from` and `give_sfz` hand them over without touching the
  heap, leaving what the engine lets go of in the slot;
  `take_finished_instrument` hands back the SFZ instruments sampler parts
  are done with. The output is bit for bit that of the plain control calls
  (`tests/handoff.rs`, with a counting allocator).
- `js/bridge.js`: `AratuBridge`, a `ManguebyteEngine` that plays through
  the Aratu Bridge plugin in a DAW, with the same methods, times in
  seconds mapped onto the DAW's position or in beats, its state, the
  DAW's transport and the plugin's counters (`js/tests/bridge.test.mjs`,
  against a stand-in socket and golden bytes shared with the Rust side).
- `manguebyte-web`, a new crate: an engine for the browser that builds,
  runs and is tested natively too. Numbered parts play an eight-voice synth
  or a General MIDI drum kit through an optional low-pass filter, an
  optional reverb, gain and pan. Events are 32-byte little-endian records
  (frame, kind, part, note, channel, velocity, parameter, value) that land
  on their exact frame; the output is identical bit for bit whatever the
  size of the quanta. Records arrive through a single-producer
  single-consumer ring with a fixed byte layout, which in a browser lives
  in a `SharedArrayBuffer`, or are copied in messages without shared
  memory. Parameters have stable text ids and are described as JSON in the
  `manguebyte-params` format; the drum map gives each drum its General
  MIDI note and the symbol Aratu writes for it. The record layout, the
  ring and the drum map are the contract with Aratu, documented in the
  crate and its README.
- Built for `wasm32-unknown-unknown`, it is a module with plain
  `extern "C"` exports (ABI version 2) and no imports. `js/worklet.js` is
  the `AudioWorkletProcessor`, `js/engine.js` the main-thread helper that
  maps `AudioContext` time to frames, and `js/ring.js` the ring; 39 tests
  run them in Node.js against the built module. `examples/web` is a demo
  page with a server that sends the cross-origin isolation headers.
- The output goes through a limiter with no look-ahead that keeps every
  sample within `OUTPUT_CEILING` (about -0.3 dB). Sample rates from 3 to
  768 kHz are accepted.
- Accents: byte 9 of a record, which was padding, is now `flags`, and its
  bit 0 accents a note on, as Aratu marks a note written in capitals; the
  other bits are reserved. An accented synth note is 3.5 dB louder, opens
  its filter an octave further and attacks twice as fast; an accented drum
  is 3 dB louder with its attack sharpened. A 0 there means no accent, so
  records from older writers play as before and the ABI version stays 2.
  `EventRecord::with_accent`, `encodeRecord({ accent })` and the sixth
  argument of `noteOn` in `js/engine.js` write it.
- Five more drums, after the first six in the drum map: high tom (50,
  `t`), mid tom (47, `m`), floor tom (43, `f`), side stick (37, `k`) and a
  guitar body tap (88, `guitar_tap`, no symbol: `null` in the JSON). The
  toms are tuned membranes that fall in pitch as they settle, with the
  stick's noise; the side stick a short woody knock; the tap the thump of
  a guitar's air and top resonances with a nail's click. Each has a level
  parameter (`high_tom.level` and so on). The `drum_wavs` example writes
  every drum to a WAV file to listen to.
- Sampler parts (`InstrumentKind::Sampler`, code 2, `'sampler'` in
  `js/engine.js`) play SFZ instruments through `manguebyte-sampler`, with
  velocity, accents (3 dB louder, `SAMPLER_ACCENT_DB`), note off, choke
  and an all-notes-off that never takes less than 8 ms
  (`PANIC_FADE_SECONDS`); samples play at their own rate at the right
  ratio, read with cubic interpolation, or a windowed sinc through the
  `sampler.interpolation` parameter. `SfzLoad` loads an instrument a file
  at a time and `Engine::load_instrument` gives it to a part, whose
  sounding notes ring on with the old one. `await engine.loadSfz(part,
  url)` fetches the SFZ file and its samples; the worklet decodes them
  between render quanta, a step of at most about one file at a time, so
  loading never holds the audio up and `mb_render` never allocates. New
  exports `mb_text_ptr`, `mb_input_ptr`, `mb_sfz_begin`,
  `mb_sfz_files_json`, `mb_sfz_add_file`, `mb_sfz_finish`,
  `mb_sfz_abandon` and `mb_collect` are added beside the old ones, which
  mean what they did, so the ABI version stays 2; `js/worklet.js` looks
  for them by name. Every instrument Aratu ships loads with no warning
  (`tests/aratu.rs`, when Aratu's samples are on the machine).
- Sampler kits (`InstrumentKind::SamplerKit`, code 3, `'sampler_kit'`):
  sampler parts marked as drum kits, which play the synthesized drum for a
  note of the drum map their SFZ text has no region for (Aratu's kit has
  no guitar tap, 88), at its velocity, with its accent and through the
  part's chain, and every drum until their samples arrive. They have the
  kit's parameters for those drums. The fallback is chosen with the kind
  of part, not guessed, so that a melodic instrument with a gap in its
  keys never plays a drum.
- Playing live. Record kind 6, cancel (`EventRecord::cancel`,
  `engine.cancel(part, time)`): every event of its part due on its frame
  or later that reached the engine before it is dropped (counted in
  `EngineStats::cancelled`, `mb_stat` 10), and on that frame the part's
  sounding notes fade out over 8 ms (`CANCEL_FADE_SECONDS`), on every kind
  of part, so an edited bar can be replaced mid-way; the code was one every
  engine ignored, so the ABI version stays 2. All notes off is shown never
  to click on any kind of part: the largest step after it is never larger
  than the largest before (a cut adds 73 to 92% of the peak).
  `Engine::latency_frames`, `mb_latency_frames` and `engine.latency()` give
  the engine's latency, one render quantum, and with the context's output
  latency the whole of it.
- Effects. A part's chain can have, beside the low-pass and the reverb, a
  high-pass, a three-band EQ, drive, a bitcrusher, a compressor, a chorus,
  a flanger, a phaser, a tremolo, an auto-pan and a delay (time or tempo
  sync, feedback, damping, ping-pong), always run in that order
  (`Effect::PART_ORDER`). Putting an effect in the chain (`Chain` bits 2 to
  12) makes its memory; its switch, `<effect>.on`, is a parameter, so it
  lands on an exact frame with its settings. An effect off costs nothing,
  switching fades over 10 ms (the delay and the reverb ring on), every
  setting glides, and nothing clicks. The signal processing is
  `manguebyte-dsp`'s filters, `Compressor`, `Chorus`, `Phaser`,
  `ShaperCurve`, `Lfo`, `DelayLine` and `Reverb`. Every parameter has an id,
  a range, a unit, a scale and a default in the parameter JSON, which now
  gives each effect's parameters `"effect"` and `"visual"` (what an editor
  draws: `filter_curve`, `eq_curve`, `transfer_curve`, `lfo_shape`,
  `delay_taps`, `reverb_decay`, `bitcrush_steps`); `Engine::effect_curve`
  and the export `mb_effect_curve` give the points, worked out from the
  parameters outside the render call. Measured in `tests/effects.rs`: echo
  times to the frame and feedback exact, chorus and flanger sweeps within
  0.02 ms of their depth, phaser notches below -40 dB where the formula
  puts them, EQ gains within 0.1 dB at their centres, compressor gain
  reduction within 0.1 dB, bitcrusher steps exact, curves within 0.1 dB of
  what is measured, the same samples in quanta of 1, 7, 128 and 512, and
  no value that is not a number stuck in any effect.
- A master bus: the parts and a shared reverb (each part has a `send`)
  through a glue compressor (off until `master.glue.on`), `master.gain` and
  `manguebyte-dsp`'s look-ahead `Limiter`, made true-peak aware by a key
  channel that reads the waveform between samples eight times oversampled:
  it keeps the output under `master.limiter.ceiling`, -0.3 dBTP by default,
  and leaves it exactly as it is below. It replaces the limiter that did
  not look ahead (`LIMITER_HOLD_SECONDS` is gone). The look-ahead, 111
  frames at 48 kHz (`master_latency_frames`), is counted in
  `latency_frames`; the engine renders its parts that far ahead of the
  output, so events are still heard on their frames, and only a late event
  lands later than before. `master.tempo` and `master.beat` drive
  tempo-synced effects. Master parameters ride in records naming any part
  and no cancel drops them; `Engine::master_params_json` and
  `mb_master_params_json` describe them. The bus is skipped after 200 ms
  of digital silence, as are the delay and the reverbs while nothing
  reaches them.
- `js/engine.js`: `setEffect(part, 'delay', [0.25, 0.5], time)` (settings
  by name, by position or as one number, which is how a method chain such
  as `.delay(0.25, 0.5)` maps onto it), `setEffects(part, { delay: [0.25],
  chorus: [] }, time)` for a whole chain, `removeEffect`, `setSend`,
  `setMaster`, `effectCurve`, `effectRunning`, `masterParams`,
  `partChain`, `limiterReduction`, and the lists `EFFECT`, `CHAIN`,
  `EFFECT_ORDER`, `EFFECT_PARAMS`, `VISUAL` and `SHAPES`. Everything is
  added beside what was there, so the ABI version stays 2.
- The instruments of `manguebyte_dsp::instruments` in parts, instrument
  codes 4 to 9: `plucked` (nylon and steel guitar, finger and slap bass,
  eight voices), `fm` (electric piano, tubular bell, FM bass, eight),
  `organ` (drawbars, percussion, click, leakage, sixteen voices on one
  manual, through a rotating speaker that is part of the instrument, its
  speed a parameter, `organ.rotary`), `analog_kit` (the 808-style machine
  on the drum map, its voices sharing a choke group; the ride and the
  guitar tap, which it does not have, are the synthesized kit's),
  `kick_bass` and `acid` (one voice with legato, so a note on before the
  last note's note off slides). Each has a preset where it has several
  (`<kind>.preset`, which moves the knobs it covers on its frame) and its
  main knobs, with units, ranges, scales and defaults in the parameter
  JSON; the crate's README lists them all. Accents reach every voice as an
  argument of the note (`Synth::note_on_accented`), the synth's too.
  `Engine::set_instrument`, `mb_set_instrument` and `setInstrument` give a
  part another kind and keep its chain; an instrument's memory is made
  there or by `create_part`, never while rendering. A cancel fades the
  notes sounding over 8 ms while the notes after it play in full, as on
  every kind (each of these parts keeps two synths of its voices for it),
  and all notes off fades the organ and the drum machine. `setPreset`,
  `setRotary`, `PRESETS` and `ROTARY` in `js/engine.js`. Measured in
  `tests/voices.rs`: every kind within a cent of equal temperament (0.7
  cents at worst), velocity and accents louder and brighter, slides that
  glide, the hats choked and the fallback drums identical to the drum
  kit's, the same samples in quanta of 1, 7, 128 and 512, finite whatever
  the knobs. The ABI version stays 2: codes, parameters and the export are
  added. The `aratu_song` example renders eight bars of all of them
  through the engine to WAV files.
- The curves of the effects and the master bus are `manguebyte-dsp`'s
  response curves (`SvfResponse`, `BiquadResponse`, `CompressorTransfer`,
  `LimiterTransfer`, `ChorusSweep`, `PhaserSweep`, `LfoCycle`,
  `DelayTaps`, `ReverbDecay`), from the settings the parameters hold; the
  axes are as they were, and the reverb's tail is drawn at 1 kHz with its
  damping.
- Every kind of instrument and every preset plays at one loudness: its
  standard phrase (`Phrase`: a two-bar melody, a bass line, two chords or
  a groove, at velocity 0.8) comes out of a part at -24 LUFS
  (`LOUDNESS_TARGET_LUFS`, ITU-R BS.1770-4, measured with
  `manguebyte-analysis`), within 1 LU, by a make-up gain per kind and
  preset (`InstrumentKind::calibration`, `preset_param`). Before, they
  spread over 18.9 LU, the steel guitar 9 LU under the target and the
  kick bass 10 over. The make-ups are pure gains, so velocity and accents
  keep their dynamics, and -24 is the loudest target at which no single
  note of any kind, accented at full velocity, reaches the limiter (the
  drum machine's snare peaks at -0.6 dBTP). Levels change: the drums play
  4.8 dB lower, the kick bass 9.9, the steel guitar 9 dB higher. A kind or
  a preset without its row does not compile, and `tests/loudness.rs`
  fails for a row off the target, saying what its make-up should be.
- Sampler parts measure each instrument as it loads, playing their kind's
  phrase offline through the sampler's voices (the melody in the
  instrument's range; for a sampler kit the groove on its own drums), and
  play it at the make-up that brings it to the target
  (`Engine::sampler_make_up_db`), held back where its peaks would pass
  -1 dBFS at full velocity, accented (`NORMALIZE_PEAK_DB`), within 24 dB
  (`NORMALIZE_RANGE_DB`): two instruments recorded 12 dB apart land on
  -24.00 LUFS both. `sampler.normalize` (on by default) switches it, the
  level gliding over 20 ms while notes sound;
  `Engine::load_instrument_unmeasured` loads an instrument as it is. The
  measurement is a control call's: `Engine::load_instrument` makes it at
  once, and `js/worklet.js` between render quanta through the new export
  `mb_sfz_measure`, 8 192 frames a quantum (`PROBE_STEP_FRAMES`), 28
  quanta for a load. `manguebyte-analysis` is now a dependency of
  `manguebyte-web`. The ABI version stays 2.
- A sampler or sampler kit part plays its instrument as soon as the
  samples are decoded, before its loudness is measured: Aratu's first
  preview of a freshly loaded kit was silent, the notes landing before the
  instrument. Until the measurement ends, some 75 ms later in a worklet,
  the part plays at a provisional make-up estimated from the energy the
  phrase's notes read from the samples (within 0.22 dB of the measured
  one on every fixture), then glides to the make-up measured over 20 ms.
  A clone of the instrument is measured, so the part's round robins never
  hear it and its output does not depend on the measurement's steps.
  `loadSfz` resolves once the part plays the instrument, with the same
  summary, and its promise has `normalized`, which resolves with
  `{ makeUp }` when the measurement is done; natively
  `Engine::install_instrument`, `measure_instrument`,
  `sampler_measuring` and `sampler_provisional_make_up_db`; the new exports
  `mb_sfz_install`, `mb_sampler_measure` and `mb_sampler_make_up_db`, and
  status -102 in JavaScript. The ABI version stays 2.
- `manguebyte-sampler`: an `Instrument` is `Clone`, cheaply, its clones
  sharing the decoded samples and regions and keeping round robins and
  random numbers of their own; `Instrument::note_energy` estimates the
  energy of what a note plays, without rendering it.
- `manguebyte-web` plays the newer voices of `manguebyte-dsp`, as six new
  instrument kinds, codes 10 to 15: `drum_kit` (`DrumKitVoice`: the
  acoustic kit by modal synthesis, the 808, 909, 606 and CR-78, and kits
  for trap, techno, house, drum and bass and lo-fi, `drum_kit.preset`),
  `poly` (the polyphonic synthesiser and its 68 presets, `poly.preset`,
  with macros on the cutoff, resonance, attack, release, unison detune and
  spread, the modulation wheel and `poly.voices`), `mallet`, `bowed`,
  `wind` and `choir`, each with its presets and main knobs. A drum kit
  answers the drum map, and a drum of the map its kit has no piece for
  (the guitar tap on every kit, the 606's side stick, the CR-78's toms) is
  the synthesized drum, to the bit; Aratu's clap and shaker keys play the
  kit's clap and maracas where it has them. The newer voices render in
  stereo. The synthesiser's monophonic and legato presets slide, and so
  do the winds (`wind.legato`, on by default) and the strings and the
  choir with `bowed.legato` and `choir.legato`. Every kind and every
  preset, 102 rows more, plays its phrase at -24 LUFS (all within 0.07
  LU); the drum kits, the violin's pizzicato and Plucked String play
  narrower dynamics, so that no accented note at full velocity reaches the
  master limiter (the acoustic kit's kick peaks at -0.7 dBTP;
  `drum_kit.velocity` and `drum_kit.accent` widen a kit's again). Voices
  are capped per part from what they cost in WebAssembly, measured by the
  new `examples/voice_cost.mjs` on a 15 W laptop: 12 for the kits and the
  mallets, 6 for the strings and the choir, 4 for the winds, and for the
  synthesiser's polyphonic presets 4 to 8 by preset, as many as keep a
  part within 40% of a core there (a voice costs 3 to 16%). Rendering
  stays allocation free and the same in every quantum. `js/engine.js`
  names the kinds and their presets (`INSTRUMENT`, `PRESETS`);
  `examples/new_voices_songs.rs` renders a song for each family. The ABI
  version stays 2.
- `manguebyte-web` keeps a scope and levels for every part, for Aratu's
  editor to draw: its latest 4 096 frames (`SCOPE_FRAMES`) of what it puts
  into the master bus, after its effects, gain and pan, and its peak (rising
  at once, falling 20 dB in 1.7 s, `PEAK_RETURN_SECONDS`) and RMS (0.3 s,
  `RMS_SECONDS`) levels per channel. The render call writes them into a
  ring per part, a frame at a time, never allocating, and they are the same
  bits whatever the quanta. `Engine::part_scope`, `part_scope_into`,
  `part_scope_end` and `part_levels` read them (`PartScope`, `PartLevels`),
  as do the new exports `mb_scope_frames`, `mb_part_scope`,
  `mb_scope_ptr`, `mb_part_scope_end`, `mb_part_levels` and
  `mb_levels_ptr`, which never allocate. In a cross-origin isolated page
  the worklet copies them after every quantum into a `SharedArrayBuffer`
  of one sequence-locked slot per part (`js/scope.js`, 33 KiB a part),
  which `engine.partScope(part, frames)` and `engine.partLevels(part)` read
  without a message; without shared memory, or with `scopes: false`, they
  ask the worklet. A part made again keeps its scope. Status -103 says a
  module has no scopes. The ABI version stays 2.
- `manguebyte-web`'s drive has a fifth curve, `drive.shape` 4, the tube
  (`'tube'` in `SHAPES`, `tube_curve`): `¾·(tanh(1.5x + ½ ln 2) − ⅓)`, a
  hyperbolic tangent biased a third of the way up, in the manner of a
  triode, so that the positive half flattens sooner than the negative and
  a wave gains even harmonics (18 dB below a kilohertz at the defaults,
  where the odd curves give none); a first-order 5 Hz high-pass
  (`TUBE_DC_HZ`) after it takes out the offset that leaves. Its slope at
  rest is 1, and a phrase plays within 0.6 LU of the tanh's loudness.
- Aratu's Brazilian percussion keys sound on every `drum_kit` preset:
  the agogô, ganzá, cuíca, triangle, surdo, pandeiro, zabumba, tamborim,
  alfaia, gonguê and cajón of `DrumKit::brazilian`, and its hand clap on
  the kits without one (the 606 and the CR-78), on the keys of the
  crate's README. They are the same instruments at the same level on
  every kit: each kit's make-up is taken off them and their velocity
  made that of a 24 dB range at 0.8, so that a line of eighth notes of
  each sits 6 to 17 LU under the target (`tests/percussion.rs`, every
  key on every kit), and none, accented at full velocity, reaches the
  master limiter (`tests/loudness.rs` now strikes them too).

### Hosting

- `manguebyte-host`: load CLAP and VST 3 plugins made by anyone and run them
  as a `Processor<f32>`, alone or as a node of a graph. The thread rules are
  types: a main-thread handle owns loading, parameters, state and the
  plugin's requests, and activating it yields the audio-thread half, which
  is `Send` and allocates nothing while processing. Every event of an
  `EventBuffer` reaches the plugin on its frame (VST 3 parameter changes as
  queues with one point per event; MIDI controllers through the plugin's own
  mapping), and what the plugin sends back is collected. Strings, counts and
  pointers from a plugin are checked and bounded, and a plugin that fails
  leaves silence and an error, not a crashed host. `any` is one interface
  over both formats. The example plugins, hosted through their real entry
  points, produce output identical bit for bit to `Harness` running them in
  process, in either format. Loading a library is `unsafe`; everything after
  it is safe.
- `manguebyte-host::lv2`: hosting LV2 plugins. `read_bundle` describes a
  bundle's plugins from its `manifest.ttl` and the files its plugins point
  at, with the host's own Turtle reader (prefixes and bases in both
  spellings, relative IRIs resolved by RFC 3986, blank nodes, collections,
  literals with their escapes), which runs no code and takes a bundle as
  hostile input: limits on document length, nesting, triples, IRI length
  and distinct text, and an error with its line. A library outside its
  bundle is refused. `Lv2Library` loads the libraries, `Lv2Plugin` creates
  an instance with `urid:map` and `unmap`, `options:options` (block sizes,
  sequence size, sample rate), `buf-size:boundedBlockLength` and `log:log`
  (posted to a wait-free queue; a lone `%s` is shown as its string), and a
  plugin that requires any other feature is refused by name. Control
  inputs are its parameters, in their own unit and range; `Lv2Processor`
  runs a block in pieces at every parameter change, so each lands on its
  frame, and writes MIDI 1.0 and a `time:Position` into the event input as
  an atom sequence. State is the plugin's `state:interface` values and
  every control value, kept by URI and port symbol. LV2 fixes the sample
  rate at instantiation, so activating at another rate creates the instance
  again and carries its state over. The `any` interface speaks for LV2
  too (`Format::Lv2`). Both example plugins, hosted from bundles their own
  `export_lv2!` describes, sound the same, bit for bit, as with no host at
  every block pattern tried, with no heap use in the host.
- `manguebyte-host::scan`: finding installed plugins. `standard_paths`
  gives each format's folders on each system (with `CLAP_PATH` and
  `LV2_PATH`), `find` finds candidates by name, and a `Scanner` lists each
  CLAP and VST 3 file in a scanner process of its own, reading its
  descriptions without creating a plugin, waits a set time and kills it
  after; LV2 bundles are read in the host from their Turtle files. The
  report gives every plugin and every failure (crashed, with the exit code
  and the end of its error output; timed out; refused, with the reason). A
  `ScanCache`, saved as text, keeps what was found by path and fingerprint
  (newest write, size, file count), so only new and changed files are
  scanned again. The scanner process is any program that calls
  `serve_if_asked` first, or the crate's `manguebyte-scan` binary. Tested
  with the example plugins in all three formats and fake plugins built by
  the test that abort, hang and refuse in `init`.

### Metering and analysis

- `manguebyte-analysis`, a new crate. `LoudnessMeter` to ITU-R BS.1770-4,
  EBU R 128 and EBU Tech 3341 and 3342: K-weighting for any sample rate,
  channel weights, momentary, short-term and integrated loudness with both
  gates, loudness range, in bounded memory; every Tech 3341 and 3342 case
  that can be synthesised reads within the document's tolerance.
  `TruePeakMeter` by oversampling. `PeakMeter`, `RmsMeter`, `VuMeter`,
  `PpmMeter` (IEC 60268-10 Type I) and `StereoMeter`.
- `SpectrumAnalyzer`: any size, hop and window, ballistics, peak hold, A and
  C weighting, fractional-octave bands to IEC 61260-1, published whole to a
  user interface through a wait-free triple buffer.
- `PitchDetector`: YIN and the McLeod pitch method with a band-limited
  refinement; 1.8 cents worst case at 44.1 and 48 kHz on the tested tones,
  with no octave errors on them; `Note` names the nearest note.
- All of it runs on the audio thread without allocating and publishes its
  readings through atomics any thread can read.

### Open Sound Control

- `manguebyte-osc`, a new crate: messages, bundles and every argument type;
  encoding into the caller's buffer and strict decoding, including a
  borrowed decoder that does not allocate; address patterns with the 1.1
  `//` wildcard, matched in time bounded by the pattern and address
  lengths; UDP (unicast, broadcast, multicast) and TCP with the 1.1 SLIP
  framing. A real-time bridge decodes on a network thread and hands fixed
  events to the audio thread, where a time-tagged bundle lands on its exact
  frame.

### Real-time safety

- `NoDenormals`: a guard that makes the processor treat subnormal numbers
  as zero on the current thread, so a fading sound cannot slow it down. The
  CLAP and VST 3 wrappers, the standalone engine, the device streams and
  `Harness` hold it around every block, so plugins need not. See ADR 0006.
- Every crate that needs no `unsafe` code forbids it
  (`#![forbid(unsafe_code)]`): the facade, devices, signal processing, file
  formats, graph, MIDI, parameters, standalone, OSC, plugin, graphics,
  widgets, the interface glue (`manguebyte-gui`) and the command-line tool;
  `manguebyte-window` denies it everywhere but its Win32 backend. The
  `unsafe` that remains is listed in `docs/ARCHITECTURE.md`.
- `LogQueue` (`manguebyte_core::log`): a log the audio thread can write to.
  Posting is wait-free and never allocates, even with formatting
  (`post_fmt(level, format_args!(..))` formats into a buffer on the stack);
  messages below the queue's level are dropped before being formatted; any
  number of threads may post; the draining thread gets the messages in the
  order they were posted, across drains, and a count of the ones that found
  no room. A counting-allocator test and Miri check it.

### Processing model

- `dsp::note_input::NoteInput`: one reader of MIDI for the framework.
  Plain MIDI 1.0 is read exactly as `Event::from_midi` reads it, plus the
  high-resolution velocity prefix (controller 88). In an MPE zone, set up
  by the configuration message in the stream or by `Mpe::Zones`, a note
  gets an identifier and is reported on the zone's master channel, and
  its member channel's pitch bend (under the member bend range, 48
  semitones until registered parameter 0 says otherwise), channel
  pressure and controller 74 become `Tuning`, `Pressure` and `Brightness`.
  MIDI 2.0 notes get identifiers and their 16-bit velocities; per-note
  pitch bend (range from registered controller 0/7, 48 by default), poly
  pressure, the pitch attribute and the registered per-note controllers
  for pitch, volume and expression, pan, brightness and vibrato depth
  become expressions, and per-note management detaches and resets them.
  Channel-wide messages stay channel-wide MIDI 1.0. MIDI 1.0 values are
  widened with the specification's min-centre-max method first, so an MPE
  stream and its MIDI 2.0 equivalent give identical events. Identifiers
  made here have their top bit set and never equal a host's. Bounded,
  and real-time safe after construction.
- `Plugin::MPE` (`Mpe::Follow` by default, `Mpe::LOWER_ZONE`, `Mpe::Off`):
  how the wrappers, the standalone runner and the harness read a plugin's
  MIDI as MPE. A stream that never configures a zone reads as before.
- `Harness::schedule_midi` and `Harness::schedule_ump` deliver MIDI 1.0
  messages and Universal MIDI Packets through the plugin's `NoteInput`,
  as a wrapper does.
- `core::source`: `AudioSource`, pulled a block at a time,
  `PositionableSource`, and `BufferSource`, audio in memory played once
  or looped, positionable to the frame.
- `dsp::sources`: `MixerSource` (inputs with gains), `ResamplingSource`
  (the band-limited `Resampler`, pulled in fixed chunks so the output does
  not depend on the size of the pulls, lined up with the input),
  `ChannelRemapSource` (one channel to many, or to none),
  `ProcessedSource` (a source through a processor) and `SourceProcessor`
  (a source as a processor, for a graph node or a device callback).
- `Processor::process_with` takes a `ProcessContext` carrying one
  timestamped `EventBuffer` (notes, per-note expression, parameter values,
  modulation, MIDI), the `Transport` and a sidechain.
- `AudioBuffer::windowed` narrows a buffer to a range of frames without
  copying, and `split_at_events` uses it to apply each event on its exact
  frame.
- `ProcessContext` has a new public field, `offset`: where the buffer
  begins within the host's block, so that the pieces of a split block read
  the sidechain at their own frames. `split_at_events_with` hands each
  piece its own context, as does `ProcessContext::for_piece`, and
  `sidechain_peak` gives the sidechain's level at a frame of the piece. The
  struct is `#[non_exhaustive]`, so the field breaks no other crate. A processor
  that reads the sidechain must be given the piece's context; the older
  pattern of `split_at_events` with `without_events()` leaves the
  sidechain misaligned after the first piece.
- `Synth` and `Voice`: polyphonic voice allocation with per-note expression
  and modulation, sustain pedal and voice stealing. The synth remembers
  where the pitch wheel and each controller stand on every channel and
  tells a voice before it starts a note, so a note struck while the wheel
  is held starts bent, whichever voice it lands on.
- `Synth`: a free voice is chosen by its position, not as the oldest, and
  `reset` also clears the clock of voice ages (it keeps the pitch wheel and
  the controllers, as before), so playing the same material again, with or
  without a reset, gives the same output bit for bit. `note_on` and
  `note_off` hold the velocity to 0 to 1 and take a velocity that is not
  finite as 0.
- `Synth::note_on_accented` and `Voice::note_on_accented`: an accent,
  a second dimension of how hard a note is played (a drum machine's or a
  step sequencer's, or a note Aratu writes in capitals), passed as an
  argument of the note so that it can never be left over for the next.
  The event stream has no accent; a voice that does not implement the
  method hears a plain `note_on`.
- `Synth::set_legato` and `Voice::legato`: with legato on, a note that
  starts while a key is held on its channel takes over the newest held
  note's voice and slurs from it, and releasing the replaced note's key
  changes nothing. A voice that does not implement `legato` is struck
  again in place. Both additions have defaults, so every existing voice
  works unchanged.
- `Processor::latency_samples`, summed by chains.
- `ParamId`: a stable 32-bit hash of a parameter's text identifier.

### Graph

- `manguebyte-graph`: a processing graph that is edited while it plays.
  `Graph` is the description and `GraphEngine` the processor; a commit
  compiles a plan and swaps it in through a wait-free queue. Nodes keep
  their state across edits, removed nodes are freed off the audio thread,
  and paths of different latency are aligned automatically.

### Signal processing

- `Chorus` (1 to 8 voices, stereo spread, feedback, so also a flanger),
  `Phaser` (2 to 12 stages), `DryWet` (dry path delayed to match the
  effect's latency, seven mix laws), `Panner` (the standard pan laws) and
  `EnvelopeFollower` (peak or RMS ballistics).
- `DelayLine` reads between samples by linear, cubic or all-pass (Thiran)
  interpolation.
- `OnePole` and `LadderFilter` (a four-pole ladder solved per sample,
  12 and 24 dB low, high and band-pass, self-oscillating at full
  resonance), both stable under audio-rate modulation.
- `iir`: Butterworth, Chebyshev I and II and elliptic designs of order 1 to
  16 in four band types; `BiquadCascade` and `IirFilter` glide between any
  two designs without the state gaining energy.
- `Crossover`: Linkwitz-Riley splitters of 2 to 5 bands whose sum is flat.
- `StateVariableFilter`, stable while its cutoff is modulated at audio rate.
- `Compressor` with soft knee and linked channels; `NoiseGate` with hold.
- `Expander`: downward expansion with threshold, ratio (an infinite ratio
  makes it a gate), soft knee, attack, release, a range of at most 240 dB
  and a gain-reduction meter.
- Sidechain keying for `Compressor`, `NoiseGate` and `Expander`, opt-in:
  `with_key_source(KeySource::Sidechain)` makes one listen to the context's
  sidechain, and `KeySource::Input`, the default, keeps it on its own
  input. A wrapper that always passes a sidechain, silent when the host
  leaves it unconnected, changes nothing unless a processor asks for it,
  and each processor in a chain chooses on its own. `Oversampled` does not
  pass the sidechain to the processor inside it.
- `Convolution` with an impulse response of any length, by uniformly
  partitioned overlap-save in the frequency domain. In zero-latency mode,
  the default, the first partition is convolved directly in the time
  domain and the output is not delayed; otherwise it is late by exactly one
  partition. The output is identical bit for bit whatever the host's block
  sizes, while the response stays the same. Routings: one response for
  every channel or one per channel, and true stereo (left to left, left to
  right, right to left, right to right). The sums of the older partitions
  are spread over the samples of each partition, so with host blocks
  smaller than a partition no block carries all of them. Against direct
  convolution in double precision, the largest error measured is 1.47e-6
  of the output's RMS level in single precision, for responses of 1 to
  100,000 samples (the test fails above 2e-6), and below 1e-13 in double
  precision up to 20,000 samples. A `ConvolutionEngine` is built off the
  audio thread and handed to the playing `Convolution` by its
  `ConvolutionLoader` through a wait-free queue, with an optional
  crossfade; the old engine travels back to be dropped there, so the audio
  thread never allocates or frees. An engine that arrives during a
  crossfade waits for it to end. `ConvolutionLoader::latency` gives the
  latency of the engine sent last, so a plugin can tell when a new
  response changes it.
- `FirFilter`: a FIR filter processor for any coefficients, such as those
  of the `fir` design functions, with no latency. It chooses on its own
  between direct convolution and the partitioned FFT engine, by the number
  of multiplications per sample, or takes `FirMode` to force one.
- `WavetableOscillator` and `Wavetable`: single-cycle frames of any
  length, split into at most 2,048 harmonics and built off the audio thread
  into a mip-map of two levels per octave, each read with fifth-order
  Lagrange interpolation; the oscillator plays the level whose harmonics
  stay below half the sample rate. It morphs between frames, with an
  optional glide, takes phase modulation from its input, and is identical
  bit for bit across block sizes. A table is shared through an `Arc`, and
  `set_table` hands the old one back so that the audio thread never drops
  it. A sawtooth played at 48 kHz from A0 to C8 keeps the energy away from
  its harmonics below -125 dB, the test's limit (the worst measured was
  -131.4 dB, with the measurement's own floor below -150 dB), and stays
  within -120 dB of the ideal band-limited sawtooth.
- `Reverb`: an eight-line feedback delay network.
- `fft::Fft` and `fft::RealFft` for any length; `window::Window` with nine
  shapes.
- `Adsr::silence`.
- `Oversampled`: runs any processor at 2, 4, 8 or 16 times the sample rate
  through linear-phase half-band filters, with its delay reported.
- `Resampler` and `resample`: band-limited conversion between any two
  sample rates, in a stream or for a whole buffer.
- `Limiter`: look-ahead peak limiter whose ceiling holds for every sample.
  A sample that is not finite comes out as silence and leaves the gain as
  it was.
- `StateVariableFilter::phase_response`, the filter's exact phase at a
  frequency in every mode, and `StateVariableFilter::coefficients`.
- `Waveshaper` (hard clip, tanh, soft clip, fold), `DcBlocker`, `Noise`
  (white, pink, brown), `Lfo` with tempo sync, and `fir` design functions.
- `curve`: the curves an interface draws, computed from the settings the
  processor runs on rather than imitated. Each is a small `Copy` value,
  taken from the processor (`Filter::response`, `Compressor::transfer`,
  `Adsr::shape`, `Chorus::sweep`, `Delay::taps`, `Reverb::decay` and so
  on) or made from parameter values on any thread with the same limits;
  nothing allocates. Frequency responses (`FrequencyResponse`: complex,
  magnitude in dB, phase) of `Biquad` and `Filter` (with their
  coefficients rounded as they are held), `BiquadCascade`, `IirFilter` and
  `iir::Design` (from the form the cascade runs, exact where the
  coefficients are not), `StateVariableFilter`, `OnePole`, the linear model
  of `LadderFilter`, every band of a `Crossover` and their sum, and
  `FirFilter`; a slice, array or tuple of them is a chain whose decibels
  add up. Static transfer curves of `Compressor` (knee and makeup),
  `Expander`, `NoiseGate`, `Limiter` and `Waveshaper`; the corners of an
  `Adsr`; one cycle of an `Lfo`; the delay of each `Chorus` voice and the
  frequency of the `Phaser` stages over a cycle; the time and gain of each
  echo of a `Delay`; and the RT60 of a `Reverb` against frequency, from an
  energy model of its network. `CurveSpec` says what a curve is and how to
  draw its axes (unit, linear or logarithmic, a fitted range), and
  `log_spaced`, `Axis::fill` and `unwrap_phase` make the grids. Every
  curve was checked against the processor itself: frequency responses
  against impulse responses up to 0.45 of the sample rate (the largest
  difference measured was 4e-9 dB and 2e-11 rad, the tests allow 1e-7)
  and steady sines (1e-12 dB), transfer curves against settled steady
  levels (within 1e-9 dB), envelopes, sweeps and echoes sample by sample,
  and the reverb's RT60 against impulse responses rendered offline (see
  `ReverbDecay` for how close). The `response_curves` example writes them
  all as SVG and CSV.

### Instruments

- `Synth::set_voice_limit` lets new notes take only the
  first voices of a synth, real-time safe, so that a synth made with as
  many voices as it may need can play fewer where each costs more. A
  `PolySynthVoice` renders the last of a note out of its decimator before
  it is done, so the end of a note no longer depends on where a block
  starts.
- `manguebyte_dsp::instruments`: voices for `Synth` that sound like the
  instruments they are named after, built from the crate's own delay
  lines, filters and oscillators. Each has a settings struct with presets
  whose values are limited so that no setting can make it put out
  anything but finite numbers, answers velocity with level and timbre,
  takes accents, hands a sounding note it is taken from to a 4 ms fade
  instead of cutting it, never touches the heap while it plays (in the
  counting-allocator test) and gives the same samples whatever the block
  size. `cargo run -p manguebyte-dsp --example instrument_wavs --
  <directory>` renders a phrase on every preset to WAV files.
- `PluckedString`: Karplus-Strong with the Jaffe-Smith extensions. The
  loop's delay at the fundamental, its filters included, is solved exactly
  and an all-pass tuned at the fundamental supplies the last fraction of a
  sample: the worst error measured from 33 Hz to 2.6 kHz is 0.003 cents. A
  loss filter designed per note from the decay of the fundamental and of
  3 kHz (the decays measured are the ones set), the string's shape as it
  is let go (a triangle for a pull, a step for a strike) with the pluck
  position, pick noise, a velocity low-pass, stiffness all-passes, a
  pickup comb, body resonances and a fret barrier for slaps. Presets:
  nylon and steel guitar, finger and slap bass, whose accent is a pop.
- `FmVoice`: four operators in six algorithms, envelopes even in decibels
  that run faster up the keyboard, keyboard level scaling, velocity per
  operator, feedback, and an accent on carriers and indices. Each note
  limits its indices so that its sidebands stay under 0.45 of the sample
  rate: a held stack of full indices with feedback at C5 has -13.5 dB of
  inharmonic energy without the limit and -92 dB with it. Presets:
  electric piano (tine and tone bar), tubular bell, FM bass.
- `OrganVoice`: nine drawbars on tempered tonewheels folded back at the
  generator's ends, key click from contacts that close at different
  moments, percussion (second or third, fast or slow, soft or normal)
  single-triggered across voices through an `OrganManual`, leakage, and
  drawbars that glide. Presets jazz, gospel, full and ballad, and any
  registration written as digits. `RotarySpeaker`, a processor: a horn and
  a drum behind a Linkwitz-Riley crossover, each accelerating at its own
  pace, with Doppler, tremolo and the horn dulling as it turns away, heard
  by two microphones.
- `AnalogKitVoice`: sixteen drums in the manner of the 808 on the General
  MIDI keys, modelled on the published descriptions of its circuits
  (bridged-T resonators, filtered noise, the bank of six square
  oscillators), each with level, tune, decay, tone and snap; the closed
  hi-hat chokes the open one through a `ChokeGroup`. `KickBassVoice`: the
  long kick played as a bass, with an antiderivative-anti-aliased
  saturator and slides on legato.
- `AcidVoice`: the 303-style bass: a diode ladder (each capacitor loaded
  by the next) solved per sample at twice the rate, a resonance whose
  height at the cut-off is set in decibels, the accent's short decay and
  sweep that builds over consecutive accents, and a constant-time slide
  on legato that does not strike the envelopes again.
- `DrumKitVoice`: a drum kit whose piece on each General MIDI key is
  chosen and tuned in a `DrumKit` (`Piece`: model, level, tune, decay,
  three timbre settings, pan, choke group; `LoFi`: a sampler's saturation,
  rate, word length and filter on every piece). Acoustic pieces by modal
  synthesis: drum heads in the modes of a circular membrane (the zeros of
  the Bessel functions, checked against `J_m`), struck by a Hertzian
  pulse at a radius that weights the modes, each batter mode coupled to
  the resonant head's through the air into a close pair, the pitch sharp
  after a hard strike, and snare wires as noise gated by the snare head's
  motion; cymbals as 280 to 460 resonators with a plate's modal density,
  a measured decay curve and a cascade that carries energy up the bands
  after the strike (the shimmer). The snare and the crash are calibrated
  against recordings of real ones, and tests check the recorded targets:
  the crash's decay by octave (within 0.6 to 1.5 times), the high bands
  peaking 0.1 to 0.4 s after the strike, its centroid every 100 ms
  (within 25 %) and its partial clusters; the snare's body and wire
  decays, the wires peaking 40 ms after the body, its centroid and its
  wire-to-body balance. Drum machines as recipes of their circuits' parts:
  the 909, 606 and CR-78 (with its guiro, maracas, tambourine, cowbell,
  bongos and conga), and the 808 of `AnalogKitVoice`. Presets: acoustic,
  808, 909, 606, CR-78, trap, techno, house, drum and bass, lo-fi.
  Restruck while it rings, an acoustic piece adds the new strike to its
  ringing. A ringing cymbal costs about 3.5 % of one core at 48 kHz, a
  snare 1.3 %. `cargo run --release -p manguebyte-dsp --example
  drum_kit_wavs -- <directory>` renders a tour of every kit and grooves.
- `PolySynthVoice` (`instruments::poly`): a deep polyphonic synthesiser
  and a library of 68 presets. Three oscillators (sine, triangle, saw, a
  pulse whose width is modulated, and twelve wavetables built from
  formulas, each of sixteen frames to morph through) of up to sixteen
  unison voices, detuned more densely in the middle as the classic
  supersaw is and spread with pitch neighbours on opposite sides, each at
  a random phase if asked; hard sync to oscillator 1, phase and ring
  modulation by any oscillator, unison voice by unison voice; a sub
  oscillator; white, pink and brown noise. Two filters in series or in
  parallel, each one of fifteen models: the transistor ladder (24 and
  12 dB low-pass, high-pass, band-pass), the linear state-variable filter,
  an SEM-like one morphing low-pass, notch or band-pass, high-pass, an
  MS-20-like Sallen-Key low- and high-pass with a saturating loop, combs
  with positive and negative feedback tuned for their damping, and a
  formant filter on Peterson and Barney's vowels; key tracking, envelope,
  drive and morph. Four envelopes with a curve per segment (the
  amplifier's and the filters' wired), three LFOs with six shapes, tempo
  sync, retrigger and fade-in, and a sixteen-slot matrix of source, `via`
  source and amount over 27 destinations, with velocity, accent,
  aftertouch, the wheel, the key, a random value per note and brightness
  as sources. Glide; poly, mono and legato modes (`PolySynthVoice::synth`
  sets a `Synth` up for each). Everything runs at twice the sample rate
  and comes down through a 100 dB half-band filter (20.5 samples late):
  the classic shapes are band-limited by four-point polyBLEP and polyBLAMP
  residuals that also correct sync and phase-modulation jumps, the
  wavetables are mip-mapped an octave a level. The tests measure tuning
  (within 0.012 cent from key 21 to 108), aliasing below 20 kHz from key
  72 to 103 (at most -82 dB of a saw or square, -109 dB of a triangle,
  -87 dB of the wavetables), hard sync (-97 dB between the master's
  harmonics), the phase-modulation sidebands against the Bessel functions
  (within 0.1 dB), ring modulation (the carriers 80 dB down), unison
  level, density and decorrelation, every filter's quiet response against
  `curve` (within 1e-5), key tracking, envelope and matrix cutoff against
  `LadderResponse`, envelope and LFO timing, every matrix destination and
  source, glide time and the voice modes, clicks at note on, off, steal
  and setting jumps, block-size independence and finite output under
  garbage. One held voice costs 3 % to 29 % of a core of a 15 W laptop
  processor at 48 kHz, 2 % to 12 % for the presets. The presets are
  constants (`PRESETS`, `preset`), documented in a table: basses (Moog,
  reese, wobble, sub, FM growl, house organ, acid, garage, 808 glide and
  more), leads (supersaw, square, sync, chiptune, hoover, talking),
  pads (warm, string machine, glass, drone, choir, formant, PWM, comb
  wash), plucks (house, bell, marimba, a Karplus-Strong string,
  kalimba), keys (synth piano, clavinet, FM piano, organ, vibraphone),
  brass (synth brass, stabs, a rave chord stab) and effects (riser,
  downlifter, sweeps, zap, wind, impact). `cargo run --release -p
  manguebyte-dsp --example poly_synth_presets -- <directory>` plays each
  in a phrase of its category to WAV files.
- `MalletVoice`: struck bars, tines, plates and tubes by modal synthesis
  (Fletcher and Rossing; Rossing): up to ten modes in a bank of complex
  resonators, each with its ratio, level and decay, weighted by the mode
  shapes of a free bar or a clamped tine where the mallet lands, struck
  by a smooth contact whose length is the mallet's hardness (velocity
  makes it harder, so louder and brighter), a resonator tube tuned to the
  note that blooms after the strike, the vibraphone's motor opening and
  closing the tubes and its damper on release, a steel pan's notes
  driving their octave harder the harder they are struck, a knock, and
  the box of a kalimba. Presets: marimba (1:4:10), xylophone (1:3:6),
  vibraphone, glockenspiel, celesta, kalimba, steel pan, tubular bells.
  Measured: the worst mode within 0.0074 % of its ratio, decays as set
  (a marimba's 1.60 s, tubular bells' 7.72 s), 13 to 16 dB and a higher
  centroid from soft to loud, an accent 3 dB louder and brighter, the
  tube's bloom 8.1 dB after the strike against 8.3 dB designed, the motor
  at 5.42 Hz for 5.5 Hz set, the damper's decay the release. A ringing
  voice costs 0.1 to 0.5 % of a core at 48 kHz.
- `BowedString`: a bowed string by digital waveguide (McIntyre,
  Schumacher and Woodhouse; Smith): two delay lines either side of the
  bow, the friction of rosin as a hyperbolic curve solved exactly each
  sample with its hysteresis, the bow's force, speed and position
  (Schelleng's window), losses and dispersion from the string and the
  finger, a player's ear that corrects the half sample by which friction
  flattens the note, a body of eight named modes (for the violin A0, the
  centre bout, B1-, B1+, C4, a mode near 1 kHz and the bridge hill) and
  24 narrow, unevenly spread modes of the wood above them (`wood`),
  radiated only above the air resonance, vibrato that waits and then
  grows, quickening as it does, legato as a change of finger (the string
  at its new length within 2 ms, with the finger's knock; `portamento`
  slides instead) that keeps the string or moves to the next, the bow's
  scratch as it bites (`scratch`), each player's drift of pitch, the
  bow's waver and the swell of a held note (`drift`, `fluctuation`,
  `swell`), sections of up to four players tuned apart, and pizzicato.
  `BODY_MODES` is 8 and `WOOD_MODES` 24. Presets: violin, viola, cello,
  double bass, string section, and violin, cello and bass pizzicato.
  Measured: Helmholtz motion (one slip a period) at every bow force
  across the window, 112 of 117 notes within 2 cents and their drift
  averaged over two seconds (the worst 3.9), the level of a held note
  steady to 1.1 dB without the player's swell; a slurred string at its
  new pitch within 3 to 14 ms, a portamento passing through 16 periods
  between; the violin's body peaking within 3% of each named mode and
  17 times between 800 Hz and 7 kHz (none without the wood); an accented
  attack 18 to 25 dB under the tone below half the air resonance. A
  voice costs about 1.8 % of a core, a section of four 4.2 %.
- `WindVoice`: wind instruments by digital waveguide: a reed or the lips
  as a mass and spring with Bernoulli flow (Guillemain, Kergomard and
  Voinier), or an air jet with its delay and breath noise (Fletcher),
  driving a bore with a bell and losses, brass that brightens as it is
  blown harder (Hirschberg et al.), breath from velocity, pressure, the
  breath controller and the expression pedal, vibrato and tremolo that
  wait, and a player's ear. The flute is a jet-drive model (Fletcher;
  Verge, Fabre and Hirschberg): shaped turbulence that grows with the
  blowing pressure disturbs the jet (as in Cook's flute) and is heard
  from the embouchure, vortex shedding holds a soft note's swing down,
  a harder breath drives the jet further over its threshold and further
  off the edge, and a tongue's release bursts the breath (the chiff).
  Every note is tongued (`articulation`; the lips start below a brass
  note), the player drifts, wavers and swells (`drift`, `fluctuation`,
  `swell`), and legato changes the bore's length at once, as a key or a
  valve does, with a short break in the air; `portamento` glides
  instead, as a trombone's slide can. The bell radiates the incident
  wave less its own reflection, through a high-pass for brass and the
  saxophone, so nothing comes out below the note as a thump. Presets:
  flute, clarinet (a cylinder, odd harmonics), saxophone, trumpet,
  trombone. Measured: each instrument's mean tuning error 1.0 to 2.1
  cents over two seconds of a note, its drift on; a held note steady to
  0.4 dB and 1.6 cents without the player's swell, waver and drift; a
  slur at its new pitch within 3 to 6 ms (up to 40 ms for the lips),
  no click, high-frequency burst or thump at a slur, the trombone's
  slide passing through 25 periods only with portamento; the flute's
  breath 31 dB under its tone at mezzo-forte (29 soft, 34 loud) and 15
  dB more of the sound in its attack, its tone within 6 dB of its level
  70 ms in, its second harmonic 7 dB under the fundamental at
  mezzo-forte (13 soft, 4 loud) and its harmonics falling 27 dB an
  octave. A voice costs about 1.2 to 1.6 % of a core.
- `ChoirVoice`: sung vowels by formant synthesis (Fant's source and
  filter): a glottal pulse after Klatt and Klatt with a band-limited
  closure and breath noise, darker and more open the softer it is sung,
  through five formants in cascade (Klatt's resonators) with the vowels
  a, e, i, o and u from Peterson and Barney's averages for men and
  women, blended from basses to sopranos across the keyboard, the first
  formant raised above a high note (Sundberg); a choir of up to six
  singers to a note, tuned apart and starting a few milliseconds apart,
  each with a vocal tract, a vibrato and a wobble of their own. The
  brightness expression moves the vowel. Presets: "aah" choir, "ooh"
  choir, solo voice. Measured: every formant within 5 % of its target,
  tuning within 0.0001 cents, vibrato at 5.61 Hz and 39.6 cents for 5.6
  and 40 set, a choir's level swaying 5.8 dB where a single singer's is
  steady. Six singers cost about 4.5 % of a core.
- `cargo run --release -p manguebyte-dsp --example physical_model_wavs --
  <directory>` renders every preset of the four in a phrase of its own
  idiom, normalised to -3 dBFS, and prints what a voice of each costs.
- Brazilian percussion in `DrumKitVoice`, by physical modelling:
  `DrumKit::brazilian()` puts 25 strokes on Aratu's keys
  (`instruments::percussion`, 39 and 67 to 103; `KIT_KEYS` now reaches
  103), and `DrumKit::with_brazilian_percussion` adds them to any kit on
  the keys it leaves free. The agogô's two bells and the gonguê ring the
  ring-like bending modes of an iron shell (1 : 2.83 : 5.42 : 8.77, after
  Fletcher and Rossing, section 2.20) in doublets split by the seam, with
  a second family above; the triangle a steel rod's free-bar modes (1 :
  2.76 : 5.40 : 8.93, section 2.17) in two families, radiating its high
  ones; the cuíca the axisymmetric modes of a membrane (1 : 2.30 : 3.60 :
  4.90) driven at the centre by a damp cloth's stick-slip, its pitch
  rising into the squeak and falling through the groan; the surdo, the
  zabumba (mallet and the thin stick on its bottom head), the alfaia, the
  tamborim and the pandeiro are drums with heads, their muted strokes a
  hand or the mallet on the head, the surdo's open stroke falling in
  pitch as it settles; the pandeiro's jingles are small free plates (1 :
  1.73 : 2.33 : 3.91) rattling as stochastic collisions, and the ganzá's
  beads collide in a tube of two resonances (after P. R. Cook's PhISM,
  1997); the cajón is a rectangular plate and the box's Helmholtz
  resonance near 80 Hz, its slap rattling the loose top edge; the hand
  clap is three clappers' bursts of the air between their palms (after
  B. H. Repp, 1987). Muted strokes choke open ones (choke groups 2 to
  7). Tests measure each piece's fundamental and mode structure in its
  spectrum, its level, that it falls silent at 3 to 96 kHz, that the
  output does not depend on the block size, and that it does not touch
  the heap. `cargo run --release -p manguebyte-dsp --example
  brazilian_percussion_wavs -- <directory>` renders a tour of every
  stroke and grooves of maracatu, samba, baião and coco.

### Parameters

- `manguebyte-params`: `FloatParam`, `IntParam`, `BoolParam`, `ChoiceParam`;
  linear, skewed, symmetric and logarithmic ranges; text conversion;
  `ParamSmoother`; `ParamSet` with saved state that tolerates version
  changes.
- Parameter metadata as plain data: `Param::describe` gives a
  `ParamDescription` (id, `param_id`, name, unit, min, max, default, a
  `ParamScale`, an optional smoothing and the flags), and
  `ParamSet::descriptions` and `descriptions_json` give every parameter's,
  in declaration order. A `ParamScale` is linear, logarithmic, skewed or
  stepped (with the step, the names of a choice's options and, for a
  stepped float on a curve or one whose last step falls short of the end
  of the range, its `Curve` and `end`); each documents its formula from
  value to position, so an editor in another language draws the same
  curve. The JSON is written by hand, one object per parameter with the
  keys `id`, `param_id`, `name`, `unit`, `min`, `max`, `default`, `scale`,
  `smoothing_ms` (only when the parameter declares a smoothing) and
  `flags`, escaped as RFC 8259 asks and with U+2028 and U+2029 escaped too;
  a float parameter's numbers are the shortest decimals that read back as
  the same `f32`.
- `Param::display_plain` and `Param::parse_display` turn any value into
  text with its unit and back; `ParamSet::value_to_text` and
  `text_to_value` do it by id. A choice's or a switch's names are matched
  exactly first, then trimmed, then ignoring ASCII case.
- A smoothing hint on every parameter type (`with_smoothing`, `smoothing`,
  and `smoother` on `FloatParam`), reported as `smoothing_ms`; nothing
  else about the parameter changes.

### MIDI

- `translate::Midi2ToMpe`: MIDI 2.0 per-note messages written out as MPE,
  the alternate translation for what the default one drops (M2-104-UM,
  D.2.8). Each note gets a member channel from the MPE allocator, its
  per-note pitch bend, pitch attribute and per-note controller 3, its
  polyphonic pressure and its per-note controller 74 become the
  channel's pitch bend, pressure and controller 74, sent before the
  note-on (RP-053, 3.2 and 3.3), and channel messages go to the master
  channel. The configuration message goes first, per-note management
  detaches and resets, and a wider per-note bend range is scaled to the
  members' 48 semitones.
- `ci`: MIDI Capability Inquiry, written from MIDI-CI 1.2 (M2-101-UM) and
  the profile and property exchange common rules. `parse` and `encode`
  read and write every message: discovery and its reply, endpoint
  information, invalidate MUID, ACK and NAK, profile inquiry, set on and
  off, the enabled, disabled, added and removed reports, profile details
  and profile data, property exchange capabilities and the chunked get,
  set, subscribe and notify messages, process inquiry with the MIDI
  message report, and the protocol negotiation that 1.2 deprecates.
  Reading borrows from the bytes and never panics or allocates; older
  messages read with their version's defaults and newer bytes are
  ignored. `Muid::from_seed` makes a MUID a device may take.
- `ci::property`: property data cut into chunks that fit a receiver's
  announced message size, an `Assembler` that puts chunks back together
  with bounds on memory and on messages under way and tells a chunk out
  of sequence, and Mcoded7 for binary data.
- `ci::agent::Agent`: a responder and initiator in one, with no I/O. It
  answers discovery and endpoint inquiries, lists and turns its profiles
  on and off on request and reports them, reports property requests for
  the application to answer with `reply_property`, chunks requests and
  replies for the receiver, times unanswered requests out with `tick`,
  ends them on a NAK, answers deprecated and unsupported inquiries with a
  NAK and malformed messages meant for it with one, and takes a new MUID
  and invalidates the old when another device uses it. Peers, the
  outgoing queue and reassembly are bounded. Not yet checked against
  another implementation.
- System common and real-time messages; `StreamParser` for raw byte streams
  with running status and SysEx; reading and writing standard MIDI files.
- `ump`: Universal MIDI Packets with typed access to every message of
  UMP 1.1.1, flex data and stream messages included, checked against the
  specification's own examples.
- `translate`: MIDI 1.0 to 2.0 and back as the specification prescribes,
  scaling verified exhaustively for every 7-bit and 14-bit input.
- `rpn` (RPN and NRPN), `mpe` (zones, configuration message, channel
  allocator, note tracker) and `keyboard` (keys down with the pedal, read by
  an interface while the audio thread writes, never showing a held key as
  released).

### File formats

- `opus`: an Ogg Opus decoder written from RFC 6716, its updates in RFC
  8251, and RFC 7845: SILK in fixed point, bit for bit as the reference
  decodes it, with its stereo prediction and resampler; CELT at every
  bandwidth and frame size, transients, intensity and dual stereo and the
  post-filter; hybrid frames; the redundant frames of a change of mode;
  packets of up to 120 ms; multistream packets of up to 255 channels with
  the mappings of RFC 7845, handed out in the order of WAV. Pre-skip, end
  trimming and the output gain are applied: files libopus wrote decode to
  exactly the length encoded, SILK alone bit for bit as libopus decodes
  it, CELT within 8e-5 (within 1.1e-6 with the `2^x` approximation of the
  libopus FFmpeg links). `AudioReader` reads it block by block and seeks
  exactly within reach of what it has decoded, and with 800 ms of
  pre-roll elsewhere. Lost and empty packets come out as silence: there is
  no packet loss concealment. `FileFormat` has the variant `OggOpus` and
  `FormatError` the variant `Opus`.
- `vorbis::write` and `AudioWriter::vorbis`: an Ogg Vorbis encoder written
  from the Vorbis I specification, at a variable bitrate of quality 0 to
  10 (`VorbisOptions`), 1 to 255 channels at any rate. The forward MDCT
  with long and short blocks switched at transients, floors of type 1
  fitted to a masking model (Zwicker's critical bands, Johnston's
  tonality, Terhardt's threshold in quiet), residues of type 2 for one or
  two channels and of type 1 for more, square polar stereo coupling, and
  Huffman codebooks designed from counts of what it codes, sent in the
  setup header and read back with the decoder's own parser. Comments and
  pictures (`METADATA_BLOCK_PICTURE`) come from `Metadata`. Lengths are
  exact through this decoder, FFmpeg's and libvorbis. On the stereo test
  signal at 44.1 kHz: 77, 124 and 173 kbit/s at qualities 0, 5 and 10,
  the noise 0.4, 11 and 23 dB under an independent masking measure, 40 to
  300 times faster than real time.
- `mp3::write` and `AudioWriter::mp3`: an MP3 encoder written from
  ISO/IEC 11172-3, MPEG-1 layer III at 32, 44.1 and 48 kHz, mono or
  stereo, at a constant bitrate of 32 to 320 kbit/s or a variable one of
  quality 0 to 10 (`Mp3Options`). The polyphase analysis filter bank and
  MDCT of Annex C with the decoder's tables, short blocks at attacks,
  mid/side stereo when it is cheaper, quantisation to the masking model,
  the bit reservoir, Huffman tables and regions chosen for the fewest
  bits, and a Xing or Info header with a LAME tag of delay and padding, so
  that this decoder and FFmpeg give back exactly the samples encoded. Tags
  and pictures go into an ID3v2.4 tag. FFmpeg's floating-point decoder
  comes within 1.2e-6 of this crate's on what it writes. On the stereo
  test signal at 44.1 kHz the noise lies 2.8, 7.6 and 14.5 dB under the
  masking measure at 128, 192 and 320 kbit/s; 25 to 50 times faster than
  real time in stereo.
- The masking model and transient detector the two encoders share are
  in a module of their own; a test helper measures the noise-to-mask
  ratio of a decode against its source with a model apart from theirs.
- `metadata`: one model for what files say beside their audio, the same
  for every format. Typed fields for title, artist, album, date, track,
  genre, comment, copyright, tempo, key, ISRC, the Broadcast Wave
  originator and time reference with the rest of `bext` (EBU Tech 3285,
  loudness included), `iXML` kept as text, an instrument (root note, fine
  tune, gain, key and velocity range), loops, cue points with labels and
  lengths, and pictures; other text as tags, and every chunk not
  understood kept as it was, so that a file read and written again loses
  nothing the model does not interpret. WAV reads and writes `LIST/INFO`,
  `bext`, `iXML`, `cue ` with `LIST/adtl`, `smpl` and `inst`, and reads the
  tempo of `acid`; AIFF reads and writes `NAME`, `AUTH`, `(c) `, `ANNO`,
  `MARK` and `INST`; FLAC reads its Vorbis comment and pictures, and
  `FlacOptions::with_metadata` and `with_picture` write them with any other
  block; Ogg Vorbis comments fill the same fields, pictures included; MP3
  reads ID3v2.2, 2.3 and 2.4 (unsynchronisation, extended headers, every
  text encoding, `APIC`) and ID3v1. `wav::write_with_metadata`,
  `aiff::write_with_metadata` and `AudioWriter::set_metadata` write it;
  `AudioReader::metadata` and the `metadata` field of every decoded file
  read it. Damaged metadata never costs the audio, and no more than the
  file holds is allocated: 16 MiB a chunk, 64 MiB a file.
- `mp3` decodes MPEG audio layers I and II too, written from ISO/IEC
  11172-3 and 13818-3: every allocation table, grouped quantisers, the
  selection of scale factors, joint stereo and the CRC, with exact seeking
  like layer III. Files FFmpeg's encoder wrote decode within 3.2e-5 of its
  own decoder.
- `thumbnail`: waveform overviews. `Thumbnail` keeps the minimum, maximum
  and RMS level of every bucket of a few hundred frames and of every
  coarser level by fours, grows as audio is pushed into it, and answers a
  range at any zoom from a few dozen cells, exactly for the buckets the
  range touches; `ThumbnailBuilder` reads a file on a thread of its own
  and shares the overview as it grows; `write_cache` and `read_cache` keep
  it in six bytes a bucket and channel, checked by a checksum.
- `platform`, behind the new `platform-codecs` feature (and the facade's
  feature of that name): AAC and ALAC in MPEG-4 files, AAC in ADTS, WMA and
  CAF decoded by the system's codecs, Media Foundation on Windows and
  AudioToolbox on macOS, through `read_file`, `decode` and `AudioReader`,
  from a file or from memory. On Windows the priming an MPEG-4 file's edit
  list states is left out, which Media Foundation does not do itself.
  Elsewhere, and without the feature, these formats are recognised and
  refused with `FormatError::Unsupported`. A new CI job builds and tests
  the feature on Linux, Windows and macOS.
- Breaking: `AudioFile`, `WavFile`, `AiffFile`, `FlacFile`, `VorbisFile`
  and `Mp3File` have a `metadata` field; `FileFormat` has the variants
  `Mp4`, `Aac`, `Wma` and `Caf`, and needs 16 bytes to recognise every
  format (`FileFormat::DETECT_LEN`); `FormatError` has the variants
  `Unsupported` and `Platform`. A layer I or II file, refused before, now
  decodes, and the headers of layers I and II of MPEG-2.5, which does not
  exist, are no longer taken for frames.
- `TransportSource`: a streamed file as an `AudioSource` with a
  transport, worked from any thread through a `TransportControl` (play,
  pause, stop, seek, loop, gain) that also tells the position, whether it
  is playing or seeking, and the underruns. The existing worker reads
  ahead; both queues are wait-free on the audio side. Seeks land on the
  exact frame, loops go round sample for sample, a late worker is counted
  and nothing is skipped, and declicking (on by default) fades starts and
  pauses and glides the gain over one block.
- `vorbis`: an Ogg Vorbis decoder written from the Vorbis I specification
  and RFC 3533: floors of type 1, residues of types 0, 1 and 2, codebooks
  of every lookup type, channel coupling, both block sizes, 1 to 255
  channels handed out in the order of WAV, and the comments. A floor of
  type 0, which no encoder in use writes, is refused with an error that
  says so. Files libvorbis wrote decode to exactly the length encoded.
- `mp3`: an MP3 decoder written from ISO/IEC 11172-3 and 13818-3: layer
  III of MPEG-1, 2 and 2.5 at every sample rate, mono, dual channel,
  stereo and joint stereo with mid/side and intensity coding, long, short
  and mixed blocks, the bit reservoir and CRCs. ID3v2 tags are stepped
  over; a Xing, Info or VBRI header gives the length, and a LAME tag the
  samples the encoder added, which are removed, so that the audio decoded
  starts where the audio encoded did and has the length the tag states.
  Layers I and II and free format are refused.
- `AudioReader`, `decode` and `read_file` recognise both from the
  contents, and the reader seeks in both exactly: what is read after a
  seek is, bit for bit, what reading from the start gives there. In Ogg
  Vorbis by bisection over the pages, decoding two packets; in MP3 by
  counting the frames once, from their headers.
- `FileFormat` has two new variants, `OggVorbis` and `Mp3`, and
  `FormatError` two, `Vorbis` and `Mp3`: a `match` on either without a
  wildcard needs the new arms. Lossy files report 32 bits per sample and
  floating point.
- Both decoders run at a hundred times real time or more for stereo at
  44.1 kHz in a release build (`cargo run --release -p manguebyte-formats
  --example decode_speed`: about 340 times for Vorbis, 140 for MP3, on a
  busy machine).
- `AudioReader` reads WAV, AIFF and FLAC block by block from any reader,
  and seeks to any frame exactly (FLAC through its seek table, which is
  never trusted blindly, or by bisection); memory does not grow with the
  file. `AudioWriter` writes WAV, AIFF and FLAC block by block.
- `StreamingPlayer` and `RecordingWriter` play from and record to disk from
  an audio callback: a worker thread does the I/O and the audio thread only
  touches wait-free queues, counting underruns and overruns instead of
  waiting.
- A FLAC encoder written from RFC 9639: fixed and LPC predictors, all four
  stereo decorrelations, Rice coding with partition search, MD5 and seek
  table, levels 0 to 8, 4 to 32 bits. Everything it writes decodes exactly
  with this crate and with FFmpeg.
- WAV files larger than 4 GB are written as RF64, and `wav::read`, `decode`
  and `read_file` now read RF64 instead of refusing it.
- `flac::read` and `decode` now return an error for a frame whose
  checksums pass but whose samples do not fit the stream's bit depth;
  before, it panicked in debug builds and decoded to noise in release.
- `flac`: a FLAC decoder written from RFC 9639, covering every subframe
  type, both Rice codings, wasted bits, the three stereo decorrelations and
  4 to 32 bits per sample, with frame checksums verified.
- `aiff`: AIFF and AIFF-C reading (big and little-endian PCM, float) and
  writing (16 and 24-bit PCM, 32-bit float).
- `decode` and `read_file` recognise WAV, AIFF and FLAC from the contents.
- The decoders are tested against files encoded by FFmpeg and must match
  their source sample for sample; the lossy ones, against files libvorbis
  and LAME encoded from signals the tests make, must match their length
  exactly and their audio within measured bounds.

### Devices

- Devices change under a running engine without stopping it.
  `DeviceManager::start_engine` runs the callback at a fixed
  `EngineFormat` (rate, largest block, channels), prepared once; from then
  on `apply`, `restart` and `follow` change the devices under it in the
  middle of a song, and it is never stopped or prepared again: its
  `CallbackInfo::frame` counts on. Where the backend runs two streams at
  once and the output device changes, the new device fades in while the
  old one fades out, both playing, the old device copying what the engine
  renders into a wait-free ring until it hands the engine itself over
  through a wait-free queue. Where they cannot (an ASIO driver per
  process, the same device opened again, a driver's reset request) the
  old device fades out, closes, and the new one opens and fades in, the
  engine waiting so that no frame is lost; a lost device is replaced
  without a fade-out. A device at another rate gets the engine through a
  resampler (0.7 ms more), whose output does not depend on its blocks;
  one at the engine's rate with its channels gets the engine's output
  directly, with nothing copied or delayed. Channel counts are mapped by
  repeating or folding. `set_crossfade` (30 ms by default) and
  `last_swap` (`SwapReport`: how, the silence, the time to reopen,
  underruns). `AudioBackend::supports_concurrent_streams` says whether a
  backend can crossfade. `MockBackend` runs several streams when told to
  (`set_concurrent_streams`, `render_on`, `capture_on`,
  `stream_count`), and asks for restarts (`request_restart`). Proven by
  `the_song_goes_on_while_the_device_changes_under_it` in
  `tests/hotswap.rs`; measured on FlexASIO and ASIO4ALL. Limits:
  TECH_DEBT 85.
- MIDI output from the audio thread: `midi::midi_output_queue` makes a
  `MidiTransmitter`, which stamps each Universal MIDI Packet with the
  moment its frame is heard, one block late as input is, and
  `MidiOutput::spawn` the thread that sends it then. `PacketWriter`
  writes packets as MIDI 1.0 bytes: MIDI 2.0 by the default translation,
  7-bit system exclusive put back together. `MidiOutput::send_packet` and
  `DeviceManager::send_midi_packet` send one from other threads. Every
  port speaks MIDI 1.0 for now (`MidiProtocol`): the systems' own UMP
  APIs are not used yet.
- `manguebyte-pro-io`, a new crate, opt-in and under the GPLv3 alone,
  speaks to ASIO drivers itself. Its driver interface is declared by hand
  from the Steinberg ASIO SDK 2.3.4 interface definitions, used under the
  SDK's GPLv3 option; no SDK file is in the repository. It lists the
  installed drivers from the registry, loads one through COM on a thread of
  its own (a single-threaded apartment, one driver per process), asks it its
  channels, sample types, latencies, buffer sizes, rates and clocks, and
  runs a duplex callback on planar `f32` blocks, with every PCM sample type
  converted and the DSD ones refused. The host callbacks reach the stream
  through a static, without allocating or locking (tested with a counting
  allocator); `asioMessage` answers the selectors the SDK documents,
  `bufferSwitchTimeInfo` is taken when offered and `outputReady` called when
  asked for. A reset request, a new buffer size or sample rate and a loss
  of sync are only counted in the callback; `ProIoBackend` turns them into
  a restart that a `DeviceManager` carries out off the audio thread.
  `FakeDevice`, a COM-shaped driver written in Rust, runs it all in CI. Run
  here on a Behringer UMC404HD (its own driver), FlexASIO and ASIO4ALL,
  whose reset request at start is now followed by a restart instead of a
  stream that stops after half a second. A program that uses the crate is
  under the GPLv3; closed-source programs keep `cpal`'s own `asio`
  feature. No other crate depends on it, which CI checks.
  ASIO is a trademark of Steinberg Media Technologies GmbH, registered in Europe and other countries.
- An audio backend from outside the crate can run behind the device
  manager: `AudioBackend`, given to `DeviceManager::with_audio_backend`,
  with `BackendCallback` (block splitting without copies, silent output,
  frame counting), `StreamStatus` (a lost device or a restart request, both
  real-time safe), `BackendRequest`, `BackendFormat` and `BackendStream`. A
  restart request reaches the manager as `StreamLost` with the new
  `LossCause::RestartRequested`, and `follow` restarts the stream.
  `DeviceError::Other` carries such a backend's own errors.
- `MidiReceiver::read_events` and `DeviceIo::read_midi_events` hand MIDI
  to the audio thread as events, read through a `NoteInput`, so that MPE
  arrives as per-note events; the standalone runner uses them.
- `MidiInput::open_with_sysex` also hands every system exclusive message
  to a handler on the system's MIDI thread, as MIDI-CI needs.
- Device listing with stable identifiers; choice of sample rate, channel
  count and buffer size; `InputDevice`; `DuplexStream`.
- `devices::midi`: MIDI input and output ports. `MidiReceiver` stamps each
  message with its arrival time and places it inside the next block at the
  matching frame, so a player's timing is not quantised to the buffer size.
- Audio hosts: `audio_hosts` lists the system's audio APIs that can be used
  now, and `AudioHost` lists and opens the devices of one of them: WASAPI,
  CoreAudio, ALSA, AAudio, and JACK with the new `jack` feature (on Linux
  it needs the JACK development files to build). ASIO comes from `cpal`'s
  own `asio` feature, which an application turns on itself with
  Steinberg's SDK; the documentation says why this crate has no feature for
  it.
- Timing: `start_timed` on `OutputDevice`, `InputDevice` and `DuplexStream`
  hands the callback a `CallbackInfo` with the frame position, the
  backend's clock and the latencies it reports. Streams tell how many frames
  they have processed and whether the backend reported their device lost.
- `DuplexStream` follows the drift between two devices' clocks by
  resampling the input instead of dropping or padding it
  (`DuplexSettings::drift_correction`, on by default;
  `DuplexStream::clock_drift_ppm`). `Resampler::set_ratio` changes a
  converter's ratio while it runs.
- `DeviceManager`: opens the input, output and MIDI ports a `DeviceSetup`
  names and runs one `AudioCallback` on them, keeping it across restarts.
  A setup is saved as versioned text and restored with fallbacks, each
  listed in a `RestoreReport`: a device found by its name when its
  identifier changed, the default when it is missing, a rate, channel count
  or buffer size the device can do. MIDI from every open port is merged
  into the callback's `DeviceIo::read_midi`.
- Hot-plug: `DeviceManager::poll_devices` and `DeviceWatcher` report
  devices and MIDI ports added and removed, the default changing, and a
  stream whose device was lost (unplugged, reported by the backend, or a
  callback silent for two seconds). The devices are polled, every second
  by default, because no backend notifies. `DeviceManager::follow` restarts
  on the saved device when it returns and on the default when the stream's
  device is lost.
- Virtual MIDI ports: `MidiInput::create_virtual` and
  `MidiOutput::create_virtual` on macOS, iOS, Linux and the BSDs;
  `MidiError::VirtualPortsUnsupported` on Windows and Android.
- `MockBackend`: a headless stand-in for the system's devices, driven by
  hand, through which the manager, hot-plug, saved setups and duplex
  timing are tested on every system, and the device path is checked for
  allocations.
- The core, DSP, MIDI, formats and device crates and the facade build for
  Android (`aarch64-linux-android`) and iOS (`aarch64-apple-ios`) in CI, and
  the crates that do not touch devices for WebAssembly.
- `manguebyte-standalone`: `Standalone::<P>::start` runs a plugin on the
  default output device, listens to every MIDI input, gives an effect the
  default input, and accepts notes from the program itself.

### Quality

- A counting allocator fails the build if any processor, or the CLAP
  wrapper's `process`, touches the heap while processing.
- The same material rendered with different block sizes must be identical
  bit for bit.
- Miri runs the tests of the places that contain `unsafe` code that
  handles memory: the queue, the triple buffer, the CLAP, VST 3 and LV2
  wrappers and the host. It also runs the window crate's
  platform-independent code and its headless backend.
- CI checks that no crate that processes audio depends on an interface
  crate (`scripts/check-layering.sh`), checks every dependency's licence
  with `cargo deny` against the list in `deny.toml`, and runs the window
  probe on Windows.
- CI runs on pushes to branches named `ci/...` as well as `main`, so a
  change can be checked on every system before it is merged.
- CI runs `cargo mangue`'s end-to-end test on Windows, Linux and macOS:
  generate a plugin of each kind, build it, test it and bundle it, as CLAP,
  VST 3 and LV2.
- The block-size test of the facade also renders the song through a
  partitioned convolution in both latency modes, FIR filters in both
  modes, an expander and a phase-modulated wavetable oscillator, and
  requires identical output for every block pattern.
- CI builds `manguebyte-web` and `manguebyte-sampler` for WebAssembly,
  plays the sampler's module in Node.js and runs the engine's JavaScript
  tests against its module, failing if any test was skipped; Miri runs the
  native tests of the engine's WebAssembly exports; a job bundles both
  example plugins as LV2 and loads them with lilv; the Windows job runs the
  two-binaries test on the release bundles; and a check fails if two
  packages have an example of the same name, which cargo would build to
  one file.
- `docs/HOST_TESTS.md` records the tests done by hand in real hosts:
  REAPER 7.82 on Windows on 14 October 2026 (both example plugins as CLAP
  and VST 3) and on 19 October 2026 (Mangue Pluck's CLAP editor opened,
  its output under its -1 dBFS ceiling with every parameter at its
  maximum, and the Aratu Bridge applying every event a page sent).
  `docs/RELEASING.md` asks for the example plugins to be installed again
  before such a test.

### Fixed

- A released `WindVoice` could go on sounding by itself at low sample
  rates: the flute's G4 at 3 kHz held at about -25 dBFS, its B5 at 6 kHz
  too. The bore's loop high-pass, a DC blocker whose gain rises to
  `2 / (1 + R)` above its corner, gained up to 10 % there once its corner
  (a quarter of the note) was a large share of the sample rate, more than
  the bell lost, and the vortices' loss at the embouchure held the swing
  at a level. The loop now uses the high-pass scaled by `(1 + R) / 2`,
  passive at every frequency, so the loop's gain stays below the bore's
  at every rate; a test releases every preset across its range at 3 to
  22 kHz and `manguebyte-web` checks the winds at every rate again.
- After a panic in the plugin, the CLAP and VST 3 wrappers did not give it
  the parameter values the host had sent in that block, so a plugin that
  follows events alone kept the old ones. The next block now starts with
  every parameter's value, as the LV2 wrapper's does.
- `Gain` was not identical bit for bit across block sizes while it glided:
  `Smoothed::skip` added a multiple of the step where stepping adds it once
  per sample, and setting the same target again restarted the glide. Both
  are fixed, with a test that glides through blocks of many sizes.
- `AudioBuffer::peak` passed over a NaN, so a test such as `peak() < 1.0`
  could pass on garbage. A NaN now makes the peak NaN.
- `Transport::advance` could overflow in a debug build; it now saturates.
- The CLAP wrapper passed note-expression pan through unconverted: CLAP's
  runs from 0 to 1 and the framework's from -1 to 1.
- `scripts/bundle-vst3.sh` named the 32-bit Linux folder `x86-linux`; VST 3
  calls it `i386-linux`.
- A voice that finished in the middle of a block kept advancing until the
  end of it, so the next note depended on the host's block size.
- `ParamSmoother` could stall just short of its target on a long exponential
  ramp and never report that it had finished.
- A value just below zero was displayed as `-0.0`, which read back as a
  different text.

## 0.1.0 (not published)

The foundation: `AudioBuffer`, `Sample`, `Smoothed`, atomic floats, a
wait-free queue, the `Processor` trait and tuple chains, oscillator, biquad
filters, ADSR, delay, gain, MIDI channel messages, WAV files and playback on
the default output device.
