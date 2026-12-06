# Roadmap

Manguebyte aims to become the complete equivalent of JUCE for Rust. That is
years of work, so this document splits it into phases. Each phase leaves the
framework useful for a wider set of projects than the one before.

Nothing here is a promise or a schedule. It is a statement of direction, and it
changes as people show up and build things. If an item interests you, open an
issue and say so.

Legend: ✅ done · 🚧 in progress · ⬜ not started

## Phase 0: foundation (v0.1) ✅

The types everything else is built on, and enough around them to make sound.

- ✅ `manguebyte-core`: `AudioBuffer`, `Sample`, `Smoothed`, atomic floats,
  wait-free SPSC queue, decibel conversions
- ✅ `manguebyte-dsp`: `Processor` trait, compile-time tuple chains,
  band-limited oscillator, biquad filters, ADSR, delay line and echo, gain
- ✅ `manguebyte-midi`: channel voice messages, sample-accurate `MidiBuffer`
- ✅ `manguebyte-formats`: WAV reading and writing
- ✅ `manguebyte-devices`: playback on the default output device
- ✅ `manguebyte`: facade crate and prelude

## Phase 1: a complete audio toolbox

Everything a standalone audio application needs, short of a user interface.

**Devices**
- ✅ Audio input and full-duplex streams
- ✅ Device enumeration and selection; choosing sample rate and buffer size
- ✅ Hot-plug: devices and MIDI ports added and removed, the default
  changing and a stream's device lost, reported by `DeviceManager` and
  `DeviceWatcher`, which poll (every second by default) because no backend
  notifies; the systems' own change notifications are not used
- ✅ Clock-drift compensation between duplex devices by adaptive
  resampling of the input
- ✅ Choosing the audio host: WASAPI, CoreAudio, ALSA and AAudio, JACK behind
  the `jack` feature, and ASIO by either path below. No PipeWire host of
  its own, and JACK has not been run on real hardware
- 🚧 WASAPI's exclusive mode as a host of its own, `"WASAPI exclusive"`
  (`manguebyte-wasapi`): output, input and duplex, each device listed with
  what it takes exclusively or why it cannot be held. Output ran on a
  laptop's Realtek output at its shortest period, 3 ms, in #50 and has not
  been re-run since #55 rewrote its path; input and duplex are tested in CI
  with stand-ins for the devices and have run on no real device, and the
  callback is told no latencies (TECH_DEBT 123)
- ✅ ASIO drivers, by two paths. The opt-in crate `manguebyte-pro-io`
  speaks to the drivers itself and runs behind the device manager through
  the public `AudioBackend` seam; it is under the GPLv3 because it declares
  Steinberg's interface under the SDK's GPLv3 option, and has run on three
  drivers on Windows x86-64. Closed-source programs use `cpal`'s own `asio`
  feature instead, with an SDK they license themselves.
  ASIO is a trademark of Steinberg Media Technologies GmbH, registered in Europe and other countries.
- ✅ Changing devices under a running engine (`DeviceManager::start_engine`):
  the callback is prepared once at a fixed `EngineFormat`, and the devices
  change under it with a crossfade where the backend runs two streams at
  once, or a short faded gap where it cannot (an ASIO driver, the same
  device opened again, a driver's reset request). The crossfade is proven
  on the headless backend only: two real outputs have not crossfaded yet
- ✅ MIDI input and output ports, with jitter-free timing into the audio
  thread, and packets sent from the audio thread when their frame is heard
  (`midi_output_queue`, `MidiOutput`)
- 🚧 MIDI output through the systems' own Universal MIDI Packet APIs
  (`MidiOutput::open_with_protocol`): MIDI 2.0 packets leave unchanged
  through CoreMIDI's `MIDISendEventList` on macOS and iOS and the ALSA
  sequencer's UMP events on Linux, to ports that speak MIDI 2.0, with
  MIDI 1.0 bytes and the default translation everywhere else. Checked
  in CI by a loopback to the test's own endpoints (macOS, and Linux
  where the runner has the sequencer), not yet with a MIDI 2.0 device.
  Windows still sends MIDI 1.0 through WinMM: Windows MIDI
  Services' API is not reachable from the `windows` crate (TECH_DEBT
  90)

**MIDI**
- ✅ System common, system real-time and SysEx messages
- ✅ Running status and a byte-stream parser
- ✅ Standard MIDI File reading and writing, with tempo-aware timing
- ✅ MIDI 2.0: Universal MIDI Packets with every message type, and MIDI 1.0
  to 2.0 translation as the specification prescribes
- ✅ RPN and NRPN, MPE zones, channel allocation and per-note tracking, and
  a keyboard state an interface can read while the audio thread writes
- ✅ MIDI 2.0 and MPE delivered to processors as per-note events, and
  through the device and plugin layers: one `NoteInput` that devices, the
  standalone runner, the harness and every wrapper read MIDI through
- ✅ MIDI-CI: discovery, profiles, property exchange and process inquiry,
  and a device agent an application drives
- ✅ MIDI 2.0 out of plugins: notes, per-note expressions and any MIDI 2.0
  channel voice message, written as MIDI 2.0 packets, as MIDI 1.0 by the
  default translation or as MPE, and sent through CLAP, VST 3, AU (its
  MIDI output callback, MIDI 1.0), LV2 (the notify port, MIDI 1.0) and the
  standalone runner. A `manguebyte-dsp` `Processor` cannot send events by
  itself. `manguebyte-host` reads what a hosted plugin sends in all four
  formats, through one `AnyProcessor::output_events` (MIDI 1.0 from LV2
  and AU)

**DSP**
- ✅ FFT of any length, real FFT and window functions
- ✅ Spectrum analysis: short-time Fourier transform with any size, hop and
  window, ballistics, peak hold, fractional-octave bands, A and C weighting
  (`manguebyte-analysis`)
- ✅ Overlap-add resynthesis for spectral processing: an STFT processor
  with any transform size and hop whose windows overlap-add to a constant
  (others are refused), exact reconstruction, a reported latency and
  output independent of the host's blocks, with a spectral gate and
  denoiser, a spectral freeze and a basic phase-vocoder pitch shifter
  built on it (`manguebyte_dsp::stft`)
- ✅ Resampling at any ratio, and oversampling by 2, 4, 8 or 16
- ✅ State-variable filter, stable under audio-rate modulation
- ✅ FIR low-pass design (Kaiser-windowed sinc)
- ✅ One-pole and ladder filters, stable under audio-rate modulation
- ✅ High-order IIR design: Butterworth, Chebyshev I and II, elliptic, order
  1 to 16, gliding between designs without blowing up
- ✅ Linkwitz-Riley crossovers, 2 to 5 bands that sum flat
- ✅ FIR filter processor, choosing direct or FFT convolution by length
- ✅ Dynamics: compressor with soft knee, noise gate
- ✅ Look-ahead limiter whose ceiling holds for every sample
- ✅ Expander, and sidechain keying for the compressor, gate and expander,
  chosen per processor
- ✅ Reverb (feedback delay network)
- ✅ Chorus and flanger, phaser, dry/wet mixing with latency compensation,
  panner, envelope follower, interpolated delay lines
- ✅ Workstation effects, each measured: bitcrusher and sample-rate
  reducer, tremolo and auto-pan with tempo sync, ring modulator, frequency
  shifter (an elliptic all-pass 90-degree network, image 90 dB down),
  stereo widener with bass mono, transient shaper, three-band multiband
  compressor, tape saturation with wow, flutter and drift, a channel
  vocoder of 8 to 32 bands, a granular delay with a fixed grain pool, and
  a formant filter morphing A-E-I-O-U. All but the vocoder are stages of
  a part's chain in `manguebyte-web` (TECH_DEBT 129); not yet timed, nor
  in a Parabolic template (TECH_DEBT 104)
- ✅ Convolution: uniformly partitioned, with zero latency or a latency of
  one partition, true stereo, and responses swapped with a crossfade while
  playing. A non-uniformly partitioned scheme, cheaper for long responses
  at small block sizes, is not started
- ✅ Noise (white, pink, brown), LFO with tempo sync, waveshaper, DC blocker
- ✅ Wavetable oscillator: band-limited by a mip-map, with morphing between
  frames and phase modulation
- ✅ Sampler: an SFZ player (`manguebyte-sampler`): multisamples, velocity
  layers, round robin and random layers, loop points with crossfades,
  release triggers, choke groups and polyphony limits, from files or from
  memory, in WebAssembly too, open so that any program can play the
  instruments Parabolic exports. Filters per region (one to six poles,
  band-pass and band-reject) with their envelope, and modulation by
  controllers (`<opcode>_onccN`, `set_ccN`, controllers up to 511 that a
  plugin sets without MIDI) are done and measured. Samples stream from
  disk with a preload in memory, packed without loss if asked, and other
  players stream through the same layer (`SampleStore`; ADR 0014,
  TECH_DEBT 106); releases are chosen by the time a key was held and cross
  from the sustain in phase, and a model outside moves each key's pitch
  and level frame by frame (`modulate_key`, `SincReader`); LFOs, controller
  curves and smoothing
  per opcode, a second filter, the other filter types and keyswitches are
  not started (TECH_DEBT 101)
- ✅ Polyphonic voice allocation with per-note expression and modulation,
  accents and legato slides
- ✅ Tuning beyond 12-tone equal temperament (`manguebyte_dsp::tuning`):
  equal divisions of any period, Pythagorean, meantone, Werckmeister III,
  Kirnberger III, Vallotti, Young and just intonation on any key, Scala
  `.scl` and `.kbm` files, any reference pitch, transposition, detune and
  octave stretch, and the MIDI Tuning Standard's bulk dump and single note
  changes; played by every pitched instrument and the sampler, swapped
  without allocating. Checked against published cents and Caecilia 1.x's
  tables. A part of `manguebyte-web` plays in one too (`setTuning`), but
  not a drum kit or a sampler. Not done: the MIDI Tuning Standard's scale/octave
  messages, a tuning per channel or per MPE note, the drum kits
  (TECH_DEBT 108)
- ✅ Instruments: physically modelled plucked strings (guitars and basses),
  four-operator FM, a tonewheel organ with a rotary speaker, the drums and
  kick bass of the classic analogue drum machine, and an acid bass; each a
  `Voice` with presets, measured for tuning, decay, velocity and accent
- ✅ Acoustic instruments by physical modelling, with no samples: mallets
  by modal synthesis, bowed strings and winds by digital waveguide, and
  choirs and a solo voice by formant synthesis
- ✅ Drum kits: acoustic drums and cymbals by modal synthesis, calibrated
  against recordings of a real snare and crash; the 909, 606, CR-78 and
  808; kits for trap, techno, house, drum and bass and lo-fi
- ✅ A deep polyphonic synthesiser: three band-limited oscillators with
  sixteen-voice unison, wavetables, sync, FM and ring modulation; two
  filters of fifteen models; four envelopes, three LFOs and a sixteen-slot
  modulation matrix; 68 presets for electronic and pop music
- ✅ Metering: loudness to ITU-R BS.1770 and EBU R 128 (checked against the
  EBU's test signals), true peak, peak, RMS, VU, PPM, stereo correlation
- ✅ Pitch detection (YIN and the McLeod method) with note naming
- ✅ Sample-accurate events, transport and sidechain in the process call
- ✅ SIMD-accelerated buffer operations: `manguebyte_core::vector`, with
  SSE2, AVX, AVX2, NEON and WebAssembly SIMD chosen at run time and the same
  results on every processor; used by `AudioBuffer`, the WAV reader and
  writer, convolution and the graph's and browser engine's mixing. The FFT,
  resampler, oversampler and filters are still scalar (TECH_DEBT 92)
- ✅ A SIMD register type for processors' own loops
  (`manguebyte_core::simd`), the same results on every backend, and lookup
  tables (`manguebyte_core::lookup`) with ready-made sine, `tanh` and `exp`
  (ADR 0029, TECH_DEBT 126)
- ✅ Additive synthesis: `PartialBank`, a bank of sine partials with
  frequencies, gain ramps and pans set every control block, rendered a
  partial per vector lane (`vector::add_partials`), the same bit for bit on
  every backend and Caecilia's kernel bit for bit for every partial;
  amplitude held within 3e-5 for as long as it runs. 3 000 partials take
  0.16 of a core on AVX2 against a whole core for the scalar kernel. NEON
  and WebAssembly SIMD are not yet run, and a block biquad across lanes is
  not started (TECH_DEBT 103)
- 🚧 Voicing a bank of partials (`PartialBank`, ADR 0026): narrow-band air
  around each partial, an attack for each with overshoot, breath and a
  settling pitch, and wind jitter that keeps harmonics in ratio. A bank
  that asks for none of it renders the same bits as before; with it, the
  same bits whatever the blocks and on the backends run (scalar, SSE2, AVX and
  AVX2; not yet NEON or WebAssembly SIMD); its level, width, timing and depth
  measured on the output. 2 000 partials cost 1.4 to 1.6 times the plain
  kernel with air (0.05 to 0.11 of a core on AVX2), 1.8 to 2.5 (0.08 to 0.15)
  with everything on and every partial in an attack.
  In Caecilia's code but in no published version of it, and not yet judged
  by ear: its defaults are mostly judgements (TECH_DEBT 119)
- 🚧 The space around an organ's pipes (`manguebyte_dsp::space`, ADR
  0025): each pipe placed into up to 16 channels with pan, fractional
  delay, distance gain and air absorption, through shared fixed-point
  rings (300 sounding pipes into stereo in 8 to 11 % of a block's time on
  a busy laptop, bit for bit the same whatever the blocks); early
  reflections of a rectangular room by image sources up to order 6; a
  swell box. Done and tested, and in Caecilia's code but in no published
  version of it; used by no example instrument, and no frequency-dependent walls beyond one
  one-pole a path, no diffraction, no binaural output, no Doppler
  (TECH_DEBT 118)

**Formats**
- ✅ Streaming readers and writers that do not load whole files, with
  sample-exact seeking, RF64, and wait-free bridges for playing and
  recording from an audio callback
- ✅ Audio sources pulled by a device callback or a graph: a transport
  over a streamed file (play, pause, seek, loop from any thread), audio in
  memory, a mixer, a sample rate converter and a channel router
- ✅ AIFF and AIFF-C reading and writing
- ✅ FLAC decoding
- ✅ Recognising a file's format from its contents
- ✅ Ogg Vorbis and MP3 decoding, with sample-exact seeking
- ✅ Opus decoding: SILK, CELT, hybrid and multistream, gapless, with
  seeking
- ✅ FLAC encoding, checked against FFmpeg
- ✅ Ogg Vorbis encoding, at qualities 0 to 10
- ✅ MP3 encoding: MPEG-1 layer III, constant and variable bitrate,
  gapless
- 🚧 Opus encoding: CELT (music), constant and variable bitrate, frames of
  2.5 to 20 ms, up to 255 channels, any input rate, gapless, with
  metadata; SILK and hybrid frames (speech) are still to come
- ✅ Metadata, cue points and loop markers: one model for every format,
  read and written where the format allows, unknown chunks kept
- ✅ MPEG audio layers I and II
- ✅ Waveform thumbnails with a cache file
- ✅ AAC, ALAC and WMA through the system's codecs on Windows and macOS
  (`platform-codecs`)

**Networking**
- ✅ Open Sound Control: codec, address patterns, UDP and TCP, and a
  real-time bridge that puts time-tagged bundles on their exact frame

**Core**
- ✅ Parameter system: ranges, skew, text conversion, smoothing
- ✅ Parameter descriptions as data and as JSON (range, curve, steps,
  names, smoothing), for editors outside Rust such as Aratu's
- ✅ Sample-accurate parameter automation events
- ✅ Change gestures (begin and end of a user edit): a `Gesture` guard in
  the editor contract, sent to CLAP hosts as gesture events and to VST 3
  hosts as `beginEdit`, `performEdit` and `endEdit`
- ✅ Parameter state save and restore, tolerant of version changes
- ✅ Denormal protection: `NoDenormals`, held by the wrappers, the
  standalone engine, the device streams and the test harness (ADR 0006)
- ✅ Rendering on several cores inside one audio callback
  (`manguebyte_core::pool`, ADR 0015): a fixed set of jobs on workers
  started up front, output bit for bit that of one thread, a wait bounded
  by a limit with late jobs dropped and counted, no allocation or lock on
  the audio thread, parked workers when idle, real-time priority where
  the system grants it. Run and measured on Windows only; the CLAP
  `thread-pool` extension and macOS audio workgroups are not done
  (TECH_DEBT item 107)
- 🚧 Graceful degradation under overload (`manguebyte_core::governor`,
  ADR 0018): a governor that measures each block against its deadline and
  gives the instrument a budget in cost units for the next one, off when
  rendering offline, with a quality floor. Done and tested on a fake clock;
  on the real clock only on one loaded laptop, where on a real-time
  thread it held a synthetic organ asked for twice what fits at the
  target with no late block (at normal priority it kept nearly every
  block in time but thinned the organ far more than needed). `Synth`
  (with the organ voices in three tiers), `Sampler` and `PartialBank`
  spend a budget when asked to, and the CLAP and VST 3 wrappers mark a
  host's offline render, which is rendered whole; tested with fake
  clocks only. The Audio Unit and LV2 wrappers do not mark it yet
  (TECH_DEBT item 111)
- ⬜ Allocation checking in debug builds (today it is a test-only allocator)
- ⬜ `no_std` support for `manguebyte-core` and `manguebyte-dsp`

## Phase 2: plugins

Write a processor once and ship it in every format.

- ✅ `manguebyte-plugin`: the format-independent plugin API, plugin state,
  and a harness that runs a plugin in a unit test with no host
- ✅ CLAP: audio and note ports, sample-accurate events in, parameters,
  state, latency, reporting of parameter changes to the host. Checked in CI
  by the CLAP project's validator
- 🚧 CLAP `gui`, `timer-support` and `posix-fd-support` for plugins with an
  editor, tested through the C interface against fake editors and hosts,
  including `manguebyte-gui` editors in a headless window, and opened by
  the framework's own host in real Win32 windows and, on Linux, in X11
  windows under `Xvfb` driven by the host's loop (ADR 0028 part 3).
  Mangue Pluck's CLAP editor has been opened by hand in REAPER on Windows;
  no other DAW has opened one, none on Linux, and none opens on macOS yet
- ✅ CLAP extensions (issue #14): per-note automation and modulation with
  the per-note-id and per-key flags of `ParamFlags::per_note`, modulation
  converted around the value on its frame, `voice-info`, `note-name`,
  `audio-ports-config` and `audio-ports-activation` from
  `Plugin::LAYOUTS`, 64-bit ports through the 32-bit path, and transport
  events inside a block, which cut it there
- ✅ CLAP `tail` (issue #25), with the VST 3 and AU tails, from
`Plugin::tail_samples`
- ⬜ CLAP extensions still to come: note-end events,
  presets (`preset-load` and the preset-discovery factory), remote
  controls, `render`, `thread-pool` (the pool's side is
  `RenderPool::run_with`, TECH_DEBT 107), a native 64-bit path (TECH_DEBT 91)
- ✅ VST 3: audio and event buses, every automation point on its frame,
  notes with ids, tuning and note expression, the MIDI controllers a
  plugin declares through hidden parameters, parameters, units, state,
  latency. Checked in CI by Steinberg's validator on Windows, Linux and
  macOS
- 🚧 VST 3 editor interfaces: the component handler kept and used for
  edits, `IPlugView` with content scale, showing the editor once attached,
  `IPlugFrame` and `IRunLoop`, tested against fake host objects, including
  `manguebyte-gui` editors in a headless window, and opened by the
  framework's own host in real Win32 windows and in X11 windows under
  `Xvfb` (`kPlatformTypeX11EmbedWindowID`, with the host's `IRunLoop`); not
  yet opened in a DAW, and not on macOS
- ✅ VST 3 64-bit audio and bus layouts (issue #15): `kSample64` through
  the plugin's 32-bit path, `setBusArrangements` accepting the layouts in
  `Plugin::LAYOUTS` and `activateBus` switching the sidechain off
- ⬜ VST 3 still to come: program lists, note names, a native 64-bit path
  (TECH_DEBT 91)
- 🚧 Auxiliary output buses ([ADR 0017](docs/adr/0017-auxiliary-output-buses.md)):
  `Plugin::AUX_OUTPUTS` and `process_with_aux`, as CLAP audio ports
  switched by `audio-ports-activation`, VST 3 auxiliary buses switched by
  `activateBus`, Audio Unit output elements, LV2 port groups of optional
  ports, device channels in the standalone runner, and in the harness; a
  bus switched off is not rendered. Tested in process through the
  framework's own host in all four formats, and the example organ, Mangue
  Divisions, loaded from its built library as CLAP and VST 3. It passes
  the CI validators (clap-validator, Steinberg's and auval, with lilv
  listing it) and has not been in a DAW; widths
  are fixed, there are no auxiliary inputs, and an Audio Unit renders
  every element (TECH_DEBT 110)
- 🚧 Audio Unit, version 2: `export_au!` through the plain C interface,
  with formats, parameters, scheduled parameters and MIDI on their
  frames, the host's transport and state; `.component` bundles written and
  installed by `cargo mangue`; tested through its C interface on every
  system, and both example plugins pass Apple's `auval` in a macOS CI job.
  MIDI output through `kAudioUnitProperty_MIDIOutputCallback`, and the
  elements' channel counts from `Plugin::LAYOUTS`. Not yet loaded in a
  DAW. No editor, MIDI 2.0 output or factory presets
- ⬜ Audio Unit, version 3 (app extension)
- 🚧 LV2: audio and sidechain ports, parameters as control ports, MIDI and
  transport on their frames, state, latency and generated Turtle files,
  tested in process through the C interface; `.lv2` bundles written by
  `cargo mangue bundle --format lv2`, and the examples' found and read by
  lilv in CI. Not yet checked by `lv2lint` or run in any host but the
  framework's own (`manguebyte-host`); MIDI output on the notify port; no
  editor, one fixed layout
- 🚧 Plugin identity at run time ([ADR 0012](docs/adr/0012-plugin-identity-at-run-time.md)):
  `Plugin::info`, asked once per library through `plugin_info`, and
  `library_path`, read by the CLAP, VST 3, LV2 and AU wrappers, saved
  state and the harness; two copies of one library with different
  identities appended are hosted side by side in one process, through
  CLAP and VST 3, editors included, in a test run on Windows. Not yet run
  on Linux, not run on macOS (appended data breaks a signature there), and
  AU `Info.plist` and LV2 Turtle files are not rewritten per copy
  (TECH_DEBT 100)
- 🚧 Parameter names that change at run time ([ADR 0020](docs/adr/0020-parameter-names-at-run-time.md)):
  display name, short name and unit set from any thread but the audio
  thread, with ids unchanged, reported by the CLAP, VST 3 and AU wrappers
  and told to the host once per batch (CLAP `rescan(INFO)`, VST 3
  `kParamTitlesChanged`, AU `ParameterList`), tested against fake hosts
  and through `manguebyte-host`. VST 3 and AU have no main-thread call to
  ask for, so a rename waits for the host's next call that can carry it;
  LV2 hosts see the shipped names; `manguebyte-ui`'s labels show the
  names parameters were made with; not tried in a DAW (TECH_DEBT 113)
- ✅ Standalone application wrapper: sound card, MIDI ports in and out,
  input for effects
- 🚧 Standalone device settings (ADR 0021): devices by identifier, rate,
  buffer size, MIDI input ports and the MIDI output port for the plugin's
  notes (ADR 0023, with MPE or not) chosen in the options and changed
  while the plugin plays, with the same plugin instance, prepared again
  only when its rate changes (or kept at a fixed rate and resampled at
  the device's edge); a change of MIDI output port leaves no note
  hanging; a report of what each change opened and what fell back;
  settings saved as text; a ready-made audio settings view in
  `manguebyte-ui`, glued to the standalone by `manguebyte-gui`'s
  `standalone` feature (ADR 0022), with the MIDI output port for a
  plugin that sends notes. Tested on the headless backend only; the view
  has no host, channel or MPE section (TECH_DEBT 114, 115, 116)
- 🚧 Aratu Bridge (`plugins/aratu-bridge`): an example CLAP, VST 3 and AU
  instrument that plays an Aratu page's music in a DAW, in time with its
  transport, from the control calls and events the page sends over a
  local WebSocket ([docs/ARATU_BRIDGE.md](docs/ARATU_BRIDGE.md)). Tried
  by hand once, as a CLAP in REAPER on Windows with a Chromium page on
  `http://127.0.0.1`; other DAWs, other browsers and `https://` pages are
  not tried yet. No editor, one stereo output
- 🚧 Tooling: `cargo mangue` bundles (CLAP, VST 3, LV2 and AU), installs and
  validates plugins and creates new plugin crates from templates; macOS
  bundles get an ad-hoc signature and universal binaries. Signing with a
  real identity and notarisation are not started, and there is no LV2
  validator in it

AAX depends on a proprietary SDK and will be considered once the other formats
are solid.

## Phase 3: user interface

The design is in [ADR 0007](docs/adr/0007-user-interface-layer.md): an editor
contract in the plugin API, rendering on the CPU first, a thin window layer of
our own, and nothing claimed before its test exists.

- ✅ Editor contract and parameter gestures in the plugin API and both
  wrappers, each tested through the format's real interface against fake
  hosts
- ✅ 2D renderer on the CPU behind a seam (`manguebyte-gfx`): paths,
  gradients, images, clips, layers, a columns primitive for meters and
  spectra, damage-limited repaint that matches a full repaint bit for bit,
  and text with an embedded Inter subset. GPU rendering later, never the
  default while CI cannot test its pixels
- 🚧 Windowing, including embedding inside a plugin host
  (`manguebyte-window`, [ADR 0028](docs/adr/0028-macos-and-x11-windows.md)):
  child windows inside a host's window on Win32, on X11 (driven by the
  host's loop, with no thread of their own) and on macOS (an `NSView` in
  the host's view), and a headless backend for tests; the glue that opens
  an editor in them (`manguebyte-gui`) on Win32, X11 and macOS, with two
  plugin binaries' editors open in one process on each. Application windows with
  their loop, timers, close requests, size limits, the clipboard, files
  dropped from other programs onto widgets, and the open, folder and save
  dialogs ([ADR 0010](docs/adr/0010-application-windows.md)) on Win32 and
  on X11, where the dialogs are the desktop's own, asked of the XDG desktop
  portal over D-Bus ([ADR 0030](docs/adr/0030-file-dialogs-on-linux.md)).
  Tested headless, with real Win32 windows, under `Xvfb` with no window
  manager (the Linux dialogs against a fake portal), and on CI's macOS
  runner by drawing views into bitmaps and sending them events. By hand:
  the Linux dialogs once, on Xfce; on Windows, showing the dialogs and a
  real drag from the file manager are left to a person, and no such run is
  recorded. Not done: application windows on macOS, the clipboard, drops
  and dialogs in X11 child windows and macOS views, an editor in a macOS
  view on a Retina display or in a DAW, Wayland without XWayland
  ([TECH_DEBT](docs/TECH_DEBT.md) items 97, 124, 125, 127, 128 and 130)
- 🚧 Editors for the example plugins: Mangue Duck's (knobs, a bypass switch
  and a gain-reduction meter) and Mangue Pluck's (a knob for each
  parameter), tested headless, in real Win32 windows, and in X11 windows
  under `Xvfb` and views on CI's macOS runner hosted through CLAP and
  VST 3 (Mangue Duck's pixels read back equal to what it draws without a
  window, a drag injected reaching the hosted processor). Mangue Pluck's
  CLAP editor has been opened by hand in REAPER on Windows, showing its
  title and knobs; working its knobs there, and Mangue Duck's editor in a
  host, are not tested by hand yet
- 🚧 Layout, styling and a widget set (`manguebyte-ui`): row, column and
  stack layout, theme tokens, label, knob, slider, toggle, meter and canvas
  done; text entry (a text field, and values typed into knobs and
  sliders, with the clipboard), popup menus with submenus, a combo box,
  hover and tooltips done; scroll views (wheel, touchpad, bars, keys,
  nested views, Tab scrolling to what it focuses), lists of rows the
  application keeps with only those in sight drawn (tested with 100 000),
  selection, typing to find a row and activation, drag and drop inside
  the interface with a typed payload, a ghost, auto-scrolling and
  cancelling, and pictures fitted and sharp at 2x done
  ([ADR 0009](docs/adr/0009-scrolling-lists-and-drag-and-drop.md)); files
  dropped from other programs onto the same drop targets done
  ([ADR 0010](docs/adr/0010-application-windows.md)); tabs and a sidebar
  of pages switched without rebuilding the window, hidden pages costing
  nothing (not polled, laid out, drawn or asking for frames, tested),
  action buttons in three looks and a confirmation dialog inside the
  window with a focus trap done
  ([ADR 0013](docs/adr/0013-pages-and-modal-dialogs.md)); floating
  panels inside the window, not modal, moved by their title bar and kept
  inside it, their place and whether they are open in states the
  application keeps, raised by a press, Escape and the focus going in and
  back, done ([ADR 0019](docs/adr/0019-floating-panels.md)), without
  resizing, snapping or docking; an interface designed at one size zoomed
  to fit any window, with bars around it and everything from clicks to the
  caret in the same space, and layouts chosen by the room they get, built
  once, with no frame showing the wrong one, done
  ([ADR 0027](docs/adr/0027-zoom-to-fit-and-responsive-layouts.md)), for
  the whole window only, not per panel, tested headless and in real Win32
  windows and not yet in a program by hand; dragging out of the window, rows
  of different heights, multi-line text, drag and drop by keyboard, dialogs
  with content of their own and overflowing tab bars not started
  ([TECH_DEBT](docs/TECH_DEBT.md) items 96, 97, 105, 112 and 122)
- 🚧 Application state with undo and redo (`manguebyte-state`,
  [ADR 0008](docs/adr/0008-application-state.md)): a document tree with
  stable ids, named transactions, gestures as one step, merging by key,
  history limits, change journals polled instead of listeners, a mirror
  of the parameters that keeps host automation out of the history, the
  document saved with the plugin's state as text or binary with
  migrations, a settings file, and snapshots handed to the audio thread
  without allocating. Tested, including random edit sequences undone to
  every earlier tree; no example plugin's editor uses it yet, and it has
  not been in a DAW ([TECH_DEBT](docs/TECH_DEBT.md) item 87)
- 🚧 Audio widgets: a waveform view drawn from a multi-resolution summary
  (zoom around the pointer, markers within rules the application gives
  and onto zero crossings, a selection, a playhead), a piano keyboard
  (glissando, velocity from where a key is pressed, the computer's
  letters, keys lit and ranges marked by the application; in a plugin it
  plays the voices from the editor and lights the notes the audio thread
  plays, through lock-free states, as Mangue Pluck's editor does,
  [ADR 0031](docs/adr/0031-keys-played-on-screen.md)), an ADSR
  editor whose handles are gestures on four parameters, and a zone map
  of keys by velocities lined up with the keyboard, taking samples
  dragged from a list or from other programs, all tested headless; for
  a synth's page, pitch bend and modulation wheels (bound to parameters
  or polled to send MIDI, the bend springing back), one cycle of an
  oscillator and a wavetable stacked in depth with the frame playing
  lit, tested headless; a low tone zoomed out in the waveform view drawn
  as a solid band instead of moiré; spectrum and EQ editors not started,
  and none worked by hand in a real window yet
  ([TECH_DEBT](docs/TECH_DEBT.md) items 98 and 109)
- ✅ Design tokens and motion
  ([ADR 0011](docs/adr/0011-design-tokens-and-motion.md)): layered tokens
  (surfaces, hairlines, three text levels, one accent, categorical hues,
  semantic roles, elevation, radius, spacing, type, motion), a deep dark
  theme with glow as the default and a light editorial one, switchable at
  run time; cached, deterministic shadows and glows in the renderer;
  eased hover, press, focus and selection on the frame clock; the focus
  ring after the keyboard only; every widget restyled. Tested: an idle
  interface draws and asks for nothing, a transition repaints only its
  widget and stops, shadows are blurred once and partial renders through
  them equal whole ones, motion turns off with the system's setting.
  Not worked by hand in a host yet ([TECH_DEBT](docs/TECH_DEBT.md) item 99)
- 🚧 Accessibility: every widget describes itself (the method has no
  default) and the test harness finds widgets only that way; each frame
  lists the widgets whose description changed (`Frame::access`), such as
  names that follow the language through `TextSource`, tested headless
  with a language switch across eight widgets
  ([TECH_DEBT](docs/TECH_DEBT.md) item 102); platform adapters not
  started, so nothing reads that list yet
- 🚧 High-DPI: scale flows from the host through the contract to the
  renderer. When the host gives none, a Win32 window takes the system's
  scale, an X11 window takes `Xft.dpi` (an application window keeps its
  logical size when that changes, tested under `Xvfb`), and a macOS view
  the backing scale factor, tried in CI at the runner's factor of 1 and in
  a test window that says 2, never on a Retina display. On Win32 a change
  of scale while a window is open, such as moving it to a monitor with
  another scale, is handled but tested only with a sent `WM_DPICHANGED`

## Phase 4: hosting and graphs

- ✅ Audio processing graph, rewired while it plays, with automatic latency
  compensation
- ✅ Graph extras: sidechain routing with buses and channels, per-node event
  routing (nodes that send events included), feedback through an explicit
  delay in frames that keeps the output independent of the block size, and
  latency compensation across all of them, all editable while it plays
- ⬜ Graph extras still to come: crossfaded swaps, buffer reuse and pruning
- ✅ Hosting CLAP, VST 3 and LV2 plugins as processors, through one
  interface for all three formats, with every event on its frame; LV2
  bundles read with the host's own Turtle reader
- 🚧 A hosted plugin's auxiliary output buses read in all four formats
  (`process_with_aux` on each processor) and switched before activation
  in CLAP, VST 3 and LV2; tested against the framework's own wrappers
  only, and not yet in the one interface (`any`) or the graph, whose
  nodes have one output (TECH_DEBT 110)
- ✅ Plugin scanning: the standard folders of each format, each CLAP and
  VST 3 file listed in a process of its own with a time limit, crashes and
  hangs reported, a cache keyed by path, time and size
- ✅ Hosting Audio Units, version 2 (issue #4): components found with
  `AudioComponentFindNext` and made with `AudioComponentInstanceNew` on
  macOS, or in process from a factory function anywhere; stream formats,
  `MaximumFramesPerSlice`, channels as `SupportedNumChannels` allows, the
  main input and sidechain through render callbacks, parameters with
  `AudioUnitScheduleParameters` and MIDI with `MusicDeviceMIDIEvent` on
  their frames, the host's transport callbacks, latency, tail, `ClassInfo`
  state and bypass, through the one interface and the out-of-process
  scanner. The example plugins sound the same, bit for bit, as with no
  host, through their factories on every system and, installed, through
  AudioToolbox in the macOS CI job, where the scanner also reports a unit
  that crashes and one that hangs. No AUv3 as such, editors or factory
  presets (TECH_DEBT 93)
- 🚧 Hosted plugins' editors (issue #5): CLAP's `gui` (embedded),
  `timer-support` and `posix-fd-support`, and VST 3's `IPlugView` with
  `IPlugFrame`, content scale and, on X11 systems, `IRunLoop`, behind the
  same methods on `ClapPlugin` and `Vst3Plugin`: open in a parent window,
  size, scale, close, and the editor's requests and timers through
  `pump`. The example plugins' editors are opened, resized, rescaled and
  closed in real Win32 windows, in X11 windows under `Xvfb` and in views
  of a window on CI's macOS runner, and a knob dragged in each format
  reaches the hosted processor. On Linux the
  application polls the editor's descriptors and timers itself (there is
  no ready-made loop); no third-party plugin's editor has been opened; no
  LV2 or AU editors (TECH_DEBT 95 and 130)
- ✅ Transport, tempo map and timeline primitives: a tempo map with steps,
  linear ramps and time signatures, exact conversions between frames,
  seconds, quarter notes and bars, beats and ticks, and a real-time
  transport clock with loops and seeking, driving the harness and the
  standalone runner

## Phase 5: everywhere

- 🚧 iOS and Android: the core, DSP, MIDI, formats and device crates and
  the facade are built in CI for `aarch64-apple-ios` and
  `aarch64-linux-android` (CoreAudio and CoreMIDI; AAudio and AMidi), but
  not run on a device; no plugin format for either
- 🚧 WebAssembly and Web Audio: `manguebyte-web`, an engine running in a
  browser's AudioWorklet, fed 32-byte timestamped records through a
  shared-memory ring, with a synth, a drum kit, an SFZ sampler, the
  instruments of `manguebyte-dsp` (plucked strings, FM, an organ, an
  808-style kit and bass, an acid bass, drum kits with Brazilian
  percussion on every kit, the polyphonic synthesiser, mallets, bowed
  strings, winds and a choir), twenty-one effects in a part's chain (the
  drive with a tube curve; the formant filter, tape, ring modulator,
  frequency shifter, transient shaper, multiband compressor, widener and
  granular delay of `manguebyte-dsp` added after 0.2.0), a part's
  tuning, controllers for the SFZ instruments' `<opcode>_onccN`, a master
  bus with a true-peak limiter, and a scope and levels for every part;
  tested natively and in Node.js, its demo tried once in
  Chromium, not yet under load; the eight newer effects are not put to
  sleep in silence and the tape's delay (411 frames at 48 kHz) is not compensated
  (TECH_DEBT 129). The same engine plays in a DAW through the
  Aratu Bridge. Its first user is
  [Aratu](https://github.com/alessonqueirozdev-hub/aratu)
- ⬜ Embedded targets

## Beyond parity

Matching JUCE is the baseline, not the finish line. Places where a framework
designed for Rust can do better:

- Compile-time checked real-time safety for user code
- Processing graphs that the compiler can inline end to end
- Deterministic offline rendering for testing audio code in CI
- Instruments that render less, rather than glitch, when the machine
  cannot keep up: a budget learnt from each block's time
  (`core::governor`, ADR 0018), where JUCE only measures the load
- First-class CLAP support, including its newer extensions
- A plugin API in which sharing state between threads incorrectly does not
  compile
