# ADR 0032: The order of events on one frame

Status: accepted, 2026-12-15

## Context

ADR 0005 made one timestamped stream of events the way anything reaches a
plugin: notes, MIDI and parameter values, each with the frame of its block
it falls on. Events on different frames are in time order. Events on the
*same* frame stay in the order they were added, and the formats do not
agree on what that order is:

- CLAP hands the host's events in one list, in the host's order.
- VST 3 hands two lists, the parameters' points (`inputParameterChanges`,
  one queue per parameter) and the events (`inputEvents`), with nothing
  that says which of a point and a note on the same sample came first.
- LV2 and Audio Units deliver MIDI and parameter values by their own
  means, which the wrappers merge.

The VST 3 wrapper put every parameter point of a frame before the events
of that frame, which is what a plugin wants (a note-on that sets a
parameter on its own frame should be played with it), but the test
`Harness` kept whatever order a test scheduled things in, so a plugin that
only worked with the parameter first passed its tests when the test
happened to schedule it that way and could fail in a VST 3 host, and the
reverse. TECH_DEBT item 27 recorded the difference.

## Decision

**On one frame, parameter values come first, then everything else, each
group in the order it was added.** The VST 3 wrapper already did this and
keeps doing it. The `Harness` now does it too, whatever order its
`schedule` and `automate` calls came in, so a test exercises the order the
strictest wrapper gives. CLAP keeps the host's own order, which CLAP says
is the host's to give, and the plugin must not depend on a different one:
a plugin that is correct with parameters first is correct with any order
only if it reads a parameter's value when it uses it, which the polling
rule of `Plugin::process` already allows.

The reset on `setProcessing(false)` (the other half of item 27) is a
different matter: VST 3 says a processor is to flush its internal state
when processing stops, as a CLAP plugin's `reset`/`deactivate` and
`Harness::reset` do, so the wrapper calls `Plugin::reset` there.

## Consequences

- A test cannot pass by scheduling a note before its parameter on the same
  frame and relying on that; the plugin sees the value first, as in VST 3.
- CLAP and LV2 hosts that send a note first and a parameter after on one
  frame still reach the plugin in that order. The contract for plugin
  authors, in `Plugin::process`: do not rely on the order of different
  kinds of event on one frame.

## Alternatives not taken

- **Sorting every wrapper's stream the same way.** It would change what
  CLAP hosts that care about order (a parameter change meant to follow a
  note, such as a per-note modulation after the note's start) get.
- **Leaving the harness as it was.** It is the very reason the item was
  opened: the tests would not show what VST 3 does.
