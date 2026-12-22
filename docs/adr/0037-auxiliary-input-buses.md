# ADR 0037: Auxiliary input buses

Status: accepted, 2026-12-22 (the plugin's API, the harness, CLAP and VST 3;
Audio Units, LV2, the standalone runner and per-bus widths follow in a
second change)

## Context

A plugin may have inputs besides its main input and its one sidechain: the
second key of a vocoder, the carrier of a ring modulator, the reference of
a matching equaliser. `Plugin::AUX_OUTPUTS` (ADR 0017) already gives it
extra outputs; there was nothing for inputs, and `docs/JUCE_PARITY.md` and
TECH_DEBT item 110 listed it. JUCE counts every bus of its `BusesLayout`,
inputs and outputs alike, and a plugin reads each through `getBusBuffer`.

Two things had to be decided: how a plugin reads the buses, and what a bus
the host switched off looks like.

## Decision

**1. Declared like outputs.** `Plugin::AUX_INPUTS: &[AuxInput]`, each with a
name, a width and `active_by_default`, in the order hosts list them after
the main input and the sidechain. They are fixed whatever layout of
`Plugin::LAYOUTS` the host chooses.

**2. Read through a new type, in a new method.** `AuxInputs` holds one
buffer per bus, the length of the block, and `bus(index)` returns `None` for
a bus that is off, as `AuxOutputs::bus_mut` does. The plugin gets it in
`Plugin::process_with_inputs(buffer, context, output, aux, inputs)`, whose
default calls `process_with_aux` and ignores the inputs, so a plugin that has
no inputs, and every plugin written before, is untouched. Whatever runs a
plugin calls `process_with_inputs`.

The inputs are not put in `ProcessContext`, where the sidechain is. The
context lives in `manguebyte-dsp`, is built in many places and is cut by
`split_at_events` with an offset; an input bus is a plugin-level concept
(a name, an on/off switch) and is cut in pieces by `AuxInputs::windowed`,
as the outputs are.

**3. Off means not given; on and unrouted means silent.** A bus the host
switched off, or one a runner cannot carry at all, is `None`. A bus that is
on and has nothing routed to it holds silence, so a plugin can tell "no
second input" from "a second input that is quiet" only by whether the bus is
given. The wrappers fill the buses from the host's ports before the block and
read nothing after it, so a host that processes in place is safe.

**4. CLAP and VST 3 in this change.**

- CLAP: one audio port each after the main and sidechain ports, with the
  bus's name and width; `audio-ports-activation` switches them while the
  plugin is not active. CLAP says every port starts active, so
  `active_by_default` is not used. A host that gives fewer ports than were
  declared leaves the rest silent.
- VST 3: one auxiliary input bus each after the main and sidechain buses,
  with `kDefaultActive` as declared and `activateBus` while the component is
  inactive. `setBusArrangements` accepts an auxiliary bus only at its own
  width, as for outputs.

**5. The harness.** `Harness::process_with_aux_inputs(input, &[Option<&AudioBuffer>])`
routes audio to each bus (`None` is off); `set_aux_input_active` switches a
bus for `process` and `render`, which route nothing, so a bus that is on
reaches the plugin silent.

**6. Audio Units, LV2 and the standalone runner do not carry inputs yet.**
They call `process_with_inputs` with no buses, so a plugin sees every bus
as off. The second change adds them and per-bus widths.

## Consequences

- Nothing breaks: the trait gained a constant and a method, both defaulted.
- A plugin with auxiliary inputs runs in AU, LV2 and the standalone runner
  until they carry them, with every input off, and must say what it does
  then (a vocoder without its second input passes the first through).
- `AuxInput` repeats `AuxOutput`'s fields: a type each keeps the two lists
  from being mixed up, at the price of a few lines.

## Alternatives not taken

- **Putting the buses in `ProcessContext` like the sidechain.** It would
  carry no name or switch, and every `ProcessContext` the dsp crate builds
  would have to know about it.
- **Changing `process_with_aux`'s signature.** Breaks every plugin that has
  auxiliary outputs, for a feature most do not use.
- **One bus list for inputs and outputs.** The directions differ in who
  writes and who reads; the two types say so.
