# Tests in real hosts

Automated tests and the formats' official validators run in CI on every
commit. This page records tests done by hand inside real hosts, which CI
cannot do: what was tried, how it was measured, and what was found, good and
bad. Each entry names the commit it tested.

ASIO is a trademark of Steinberg Media Technologies GmbH, registered in Europe and other countries.

## Plugins from other makers, in CI, 22 December 2026

**Setup.** The `Third-party plugins` workflow downloads free, redistributable
plugins as binaries, checks each against the sha256 pinned in
`scripts/third-party/plugins.txt`, and runs `plugin_probe`
(`crates/manguebyte-host/examples/plugin_probe.rs`) on each bundle in a
process of its own, so a crash is that bundle's. Only compiled files are
loaded; no source of these plugins is read (ADR 0004). Linux, under `Xvfb`
with a window manager, with editors opened; Windows without editors.

| Plugin | Formats probed |
|---|---|
| Dexed 1.1.1 | CLAP, VST 3 |
| Surge XT 1.3.4 | CLAP, VST 3, LV2 (and Surge XT Effects) |
| LSP Plugins 1.2.37 (Linux) | CLAP, VST 3, LV2, 8 classes of each bundle |
| x42 limiter 0.7.3, compressor 0.7.4, EQ 0.8.13, MIDI filter 0.7.7 (Linux) | LV2 |
| setBfree 0.8.17 | LV2 |

For each plugin the probe creates it, plays it at 44.1, 48 and 96 kHz with
block sizes that are not powers of two (a chord into instruments, noise into
effects, then silence), moves every parameter (up to 32) to its ends while
it sounds, saves its state, changes the parameters and restores the state in
the same instance and in a new one, and on Linux opens the editor twice
inside an X window while audio runs. A failure is a crash, a failed load,
creation, activation or restore, non-finite output, a failed block, or a
state that does not come back; anything else is a warning in the job summary.

**What worked.** On Linux, 16 bundles and 9 of the framework's own passed.
Loading, scanning and processing at the three rates were clean for every
plugin, with latency (x42 limiter: 56 to 128 frames by rate; Surge XT
Effects: 32 frames) and tails reported, and speeds of 0.0 to 0.7 % of real
time. Editors of Dexed, Surge XT and LSP Plugins (JUCE and their own
toolkits) opened under `Xvfb` at their own sizes (913 by 569 for Surge XT,
1085 by 841 for LSP) and drew.

**What was found.**

- Surge XT's CLAP takes a loaded state up only when audio next runs: right
  after `load_state` none of 63 moved parameters read back their saved
  value, and after one render all 63 did. The plugin defers it; the host
  read the values live through `params.get_value`. The probe now runs audio
  and reads again before calling it a failure, and says so in a warning.
- LSP Plugins 1.2.37's VST 3 (Surge Filter Mono) dies with SIGFPE when it is
  given a saved state before `setupProcessing`: under gdb the frames are
  `lsp::dspu::Delay::set_delay` called from `surge_filter::update_settings`
  called from `lsp::vst3::Wrapper::setState`, all inside the plugin's
  library; the host's frame above it is `Vst3Plugin::load_state`, a single
  `IComponent::setState` call. The probe sets a new instance up before
  giving it a state (`--state-before-setup` asks for the other order) and
  the bundle then passes. This is the plugin's fault, a division by zero
  while its sample rate is still unknown; a host that gives a state before
  setup would crash it.
- setBfree is refused by `manguebyte_host::lv2` because it requires
  `worker:schedule`, which the host does not give (TECH_DEBT item 78); it is
  listed in `scripts/third-party/known-gaps.txt`.
- With one gain parameter at the end of its range LSP's Artistic Delay and
  Trigger reach +48 dBFS and Surge Filter +12 dBFS; that is what the
  parameter asks for, and a warning, not a failure.
- The editors of Dexed and Surge XT died with an Xlib `BadAtom` on a bare
  `Xvfb`; they need a window manager (the job runs `openbox`).

**Not tested here.** macOS and Audio Units from other makers (see the
workflow's results for macOS), anything heard by a person, plugins that need
a licence or a login, and the plugins' own file formats (presets, samples).

## REAPER 7.82, Windows 11, 14 October 2026

**Setup.** REAPER 7.82 (evaluation licence) on Windows 11, audio through
ASIO at 44.1 kHz with 882-sample buffers. Both example plugins,
`plugins/pluck` (an instrument) and `plugins/duck` (a sidechain effect), built
in release from commit 8e16422 with `cargo mangue install --release`, in both
formats, into the per-user plugin folders. Renders were written as 32-bit
float WAV and compared sample by sample with a script; the project files and
renders were kept on the test machine.

**What worked.**

| Test | Result |
|---|---|
| Discovery | REAPER listed all four plugins (CLAP and VST 3 of each) with the right vendor and category, and the instrument as an instrument. The CLAP versions appeared only after a manual "Clear cache and re-scan" in REAPER's CLAP preferences, although the per-user CLAP folder is on its default path |
| VST 3 class id | REAPER's project file records the same class id the wrapper derives (`E3AC906E0FE4AF333672CEE11FA34823` for the pluck) |
| CPU | 0.23 % of the machine for the pluck playing (REAPER's performance meter; the whole of REAPER at 5 %) |
| Render | A 24.8 s render of a recorded MIDI part: no NaN or infinity, no denormals, no DC offset, largest step between consecutive samples 0.18 (a pluck's attack), peak −4.71 dBFS, as REAPER measured too |
| Parameters while playing | Moving the cutoff while playing changed the sound at once, with its value shown in hertz on a logarithmic scale |
| State | All six parameters at their extremes, the project saved, closed and reopened: every value came back exactly, in both formats. The plugin's state is stored as readable text by parameter id |
| Automation | An envelope sweeping the CLAP pluck's cutoff from minimum to maximum and back over 24 s: the spectral centroid of the render rose from 476 Hz to 2231 Hz at 12 s and fell back to 462 Hz, following the envelope |
| Sidechain | REAPER showed the duck's four inputs by the names the wrapper declares (Main 1, Main 2, Sidechain 1, Sidechain 2). With nothing in the sidechain the duck was transparent; with the track routed into it, the level fell by 12.00 dB at every point measured, the value of its depth parameter |
| Sample rate | A render at 96 kHz gave the same pitch for the first note (261.18 Hz) and the same peak as at 44.1 kHz |
| Removing plugins while playing | No crash |

**What was found.** Recorded in [TECH_DEBT.md](TECH_DEBT.md) as items 41 to
43:

- The VST 3 wrapper's hidden MIDI-controller parameters are listed in
  REAPER's generic parameter view (REAPER ignores `kIsHidden`), below the
  plugin's own parameters. The CLAP versions show only the real parameters.
- Two renders of the same project with the same plugin state were identical
  for the first 12.8 s, then differed by one float32 unit in the last place
  (about 134 dB below the signal) once many voices overlapped; the point
  where they began to differ changed between renders, in both formats.
- With every parameter at its maximum the pluck reaches +27 dBFS, and its
  tuning is about 3 cents flat at middle C.

**Not tested here.** Plugin editors (the example plugins had none on that
commit), the LV2 format, and a hardware MIDI keyboard.

## REAPER 7.82, Windows, 19 October 2026

**Setup.** REAPER 7.82 on Windows, with the CLAP builds of `plugins/pluck`
and `plugins/aratu-bridge`, and for the bridge a page in Chromium served
from `http://127.0.0.1`. The bridge was built from `f7197a6` and the
pluck from `90ac28c`, both as release builds.

**What worked.**

| Test | Result |
|---|---|
| Editor | Mangue Pluck's CLAP editor opened in REAPER and showed its title and knobs. Working the knobs was not tested |
| Output ceiling | With every parameter of Mangue Pluck at its maximum, REAPER's master peaked at −1.1 dBFS, under the plugin's ceiling of −1 dBFS (`OUTPUT_CEILING_DB`) |
| Aratu Bridge | The page sent 44 events; the plugin applied 44, with none late and none dropped, following REAPER's tempo |

**What was found.** An overload reported at first was not the plugin's:
the Mangue Pluck installed on the machine was a build from before its
output ceiling. Reinstalling the example plugins before a test in a DAW is
now a step in [RELEASING.md](RELEASING.md).

**Not tested here.** Working an editor's knobs in a host, the VST 3
editors, Mangue Duck's editor, the bridge from an `https://` page or in
another browser or DAW.

## Owed by hand

What CI cannot do and nobody has tried yet is listed, step by step, in
[HAND_TESTS.md](HAND_TESTS.md): REAPER 7.82 on Windows (editors, the generic
VST 3 view, the pitch wheel and sustain on other channels, bit-for-bit
renders), a Linux DAW (the first LV2 host that did not come with the
framework), a MIDI keyboard, WASAPI exclusive input and duplex, and an Android
phone. The builds for them come from the *Hand-test builds* workflow as
downloadable artifacts. Each result is written into this page as a section
of its own, with the commit it tested, using the template at the end of
HAND_TESTS.md.
