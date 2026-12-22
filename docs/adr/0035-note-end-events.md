# ADR 0035: Note-end events

Status: accepted, 2026-12-22

## Context

A host that keeps something for each note it plays, such as the per-note
modulation and voice slots of a CLAP host, must know when to let go of it.
A note-off does not say: the sound goes on through the release, and a voice
may also be taken over by a newer note long before its release ends. CLAP
has an event for it, `CLAP_EVENT_NOTE_END`, which the plugin sends. VST 3
and the other formats know a note by its note-off alone.

The framework had no way for a plugin to say it. `docs/JUCE_PARITY.md`
listed "no note-end events yet". JUCE has no counterpart (its `processBlock`
never says when a voice ends; `Synthesiser` frees voices privately).

The plugin side is easy to get wrong: the voices of `manguebyte_dsp::Synth`
end inside a block, and a voice taken over or slurred away from ends
without a release at all.

## Decision

**1. The plugin says it, on the output stream.** `OutputBuffer::note_end(offset, note)`
writes `OutputKind::NoteEnd { note }`, the note as the host gave it
(identifier, channel and key). A plugin that does so sets
`Plugin::NOTE_ENDS`; `NOTE_OUTPUT` is not needed. Where `NOTE_ENDS` is
false the buffer has no room and the call is dropped, as for any output.

**2. `Synth::drain_ended` says which notes ended.** The host's voice for a
note lives until the plugin says it ended, so every way a note stops
sounding, or never starts, is told:

- its release ran out;
- another note took the voice over, or a legato note slurred away from it;
- the voice was stopped at once: a `NoteChoke`, controller 120 (all sound
  off), or the budget (a voice it could not afford, new or old);
- the note never got a voice: a key the tuning leaves unmapped.

A note whose voice ran out and which was struck again (same channel, key
and identifier) before the list was drained is sounding, and is taken out
of it: telling the host it ended would end the new voice. With another
identifier it is another note, and the first is told. `reset` only clears
the list: a host that resets the plugin has let go of its notes.

The list has room for two notes per voice and 256 more, set aside when the
synth is made; one that does not fit is dropped, so the audio thread never
allocates. Two per voice covers the voices that end in a block; the 256
cover notes that got no voice, which a block can have as many of as it has
events. The frame is not known: a voice runs out somewhere inside a block,
so the plugin sends the note on the block's last frame.

**3. Only CLAP sends it, and on no output port.** `events.h` says a note
end carries "port, channel, key and note_id" of the note the host started,
so it is matched to the plugin's note *input* port. The CLAP wrapper pushes
`CLAP_EVENT_NOTE_END` with the note's id, channel and key and declares an
output note port only for `NOTE_OUTPUT`: a port for `NOTE_ENDS` alone would
show the host a note output the plugin does not have. A plugin with only
`NOTE_ENDS` has room in its output buffer for the ends, and whatever else
it writes there is dropped. The end is CLAP's own event whatever dialects a
plugin's output port takes: the translators for MIDI and MPE hosts ignore
`NoteEnd`, since nothing in MIDI 1.0, MIDI 2.0 or VST 3's event set says a
voice finished, and the wrapper sends it before them. AU, LV2 and the
standalone runner have no note output for it to ride on and send nothing.
The harness keeps it in `take_output`, so a plugin's endings are tested
without a host.

**4. Mangue Pluck shows it.** It sets `NOTE_ENDS` and sends one end per
drained note; `plugins/pluck/tests/note_end.rs` checks it.

## Consequences

- A CLAP host can free per-note state exactly, instead of guessing from the
  note-off or a timeout.
- `OutputKind` gained a variant: code that matches it exhaustively must add
  an arm (listed in the CHANGELOG). The enum was already documented as
  growing with the formats' events.
- The end is reported at the end of the block it happened in, not on its
  frame; a host sees a note end up to one block late.
- Hosted CLAP plugins' `NOTE_END` events are not read by `manguebyte-host`
  (TECH_DEBT item 141).

## Alternatives not taken

- **Sending the end on the exact frame.** The voice's `is_active` is read
  once per piece of a block; the exact frame would need every voice to say
  it, and a host cannot use it earlier than the block's end anyway, for the
  note port is read when the block returns.
- **Ending a note when its note-off arrives.** Wrong for every release
  longer than a block, which is the case the event exists for.
- **Making the other formats send something.** Inventing a MIDI message for
  it would make a plugin's output depend on the host's protocol.
