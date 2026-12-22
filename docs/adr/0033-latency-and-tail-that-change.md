# ADR 0033: Latency and tail that change while the plugin runs

Status: accepted, 2026-12-15

## Context

`Plugin::latency_samples` and `Plugin::tail_samples` were read once, when
the wrappers activated the plugin. A plugin whose latency follows a knob
(a look-ahead), whose engine is swapped for one with another latency (the
convolution of TECH_DEBT item 48: zero-latency mode against partition
mode, or another partition size) or whose tail follows a decay time had no
way to say so; hosts kept compensating for the old latency, and an effect
sounded late or early. Items 22 and 48 recorded it.

ADR 0003 says state crosses threads by being polled, never pushed through
listeners. The plugin lives on the audio thread; the host is told on the
thread its format allows.

## Decision

**The plugin says nothing; the wrappers ask.** The two methods stay as
they are, with the contract that their answer may change while the plugin
runs. After every block each wrapper asks again, on the audio thread,
through `manguebyte_plugin::Timing`, which keeps what the host was last
told and says which of the two moved. Nothing allocates. A plugin that
never changes them costs two calls per block.

**Each format tells the host the way it has:**

- **CLAP.** The latency is only allowed to change while the plugin is
  being activated (`ext/latency.h`), so a new latency is not stored while
  it runs: `latency.get` goes on answering what `activate` read, and the
  host is asked to restart the plugin (`request_restart`, thread-safe).
  The next `activate` reads the new latency and, if it differs from the
  one the host was last told, calls the host's `latency.changed` (the
  latency before the first activation is zero). A new tail is stored for
  `tail.get` and the host's `tail.changed` is called, which CLAP allows on
  the audio thread; the host extension is looked up once in `init`.
- **VST 3.** The new values are stored for `getLatencySamples` and
  `getTailSamples`. The host cannot be told from the audio thread, and
  VST 3 gives a plugin no call on the main thread, so the next call that
  can carry it (`setActive`, `setState`, `setComponentState`,
  `setComponentHandler`, an open editor's refresh) calls
  `restartComponent(kLatencyChanged)`, folded into the same call as a
  pending `kParamTitlesChanged` (ADR 0020). The tail has no restart flag:
  hosts ask `getTailSamples` when they need it.
- **Audio Units.** The new values are stored for
  `kAudioUnitProperty_Latency` and `kAudioUnitProperty_TailTime`, and the
  property listeners are notified by the next call that can carry it, as
  the parameter list is (ADR 0020), because notifying locks and
  allocates.
- **LV2.** The latency port is written after every `run`; the wrapper
  already did. LV2 has no tail.
- **The standalone runner** has no host to tell and takes no action.

**The Harness** reports what a host would have heard
(`take_latency_reports`, `take_tail_reports`, with the frame of the block
after which each change was noticed), so a plugin's behaviour is tested
without a host.

## Consequences

- A CLAP plugin that changes its latency is deactivated and activated
  again by the host, which resets it; that is what CLAP prescribes.
- Under VST 3 and Audio Units a change waits for the host's next call
  that can carry it (the same limit as TECH_DEBT item 113), though the
  new value is already what the host reads if it asks.
- A plugin must keep its two methods cheap and real-time safe, since they
  now run on the audio thread after every block.

## Alternatives not taken

- **A call the plugin makes to announce a change** (`Plugin::latency_changed`
  or a handle). It would be the first push through a listener in the API
  and would need a way across threads; polling two numbers needs none.
- **Reporting only between blocks the host made quiet.** Hosts do not
  announce such moments.
