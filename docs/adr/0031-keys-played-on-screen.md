# ADR 0031: Keys played on screen are state, not a queue

- Status: accepted
- Date: 2026-12-05
- Builds on: [ADR 0002](0002-real-time-thread-model.md),
  [ADR 0003](0003-parameters-without-listeners.md),
  [ADR 0007](0007-user-interface-layer.md)

## Context

`manguebyte-ui` has had a piano keyboard (`piano_keyboard`) since the audio
widgets were added: presses, glissandi, velocity from where a key is struck,
the computer's letters, keys the application lights and key ranges. What it
played was polled from its `KeyboardState` as `NoteEvent`s, on the
interface's thread, behind a mutex, and the application lit keys by handing
it a list of notes, also on the interface's thread. That is enough for an
application with its own message loop, but not for a plugin, whose notes
are played by the audio thread:

- the audio thread must hear the keys the editor plays without locking, and
  without allocating;
- the editor must light the notes the audio thread plays, the host's
  included, without the audio thread waiting for it;
- the editor opens and closes while the plugin runs, and the plugin may be
  deactivated (no blocks processed) while the editor stays open.

`manguebyte-midi` already had the second half: `keyboard::KeyboardState`,
which the thread that handles MIDI writes in atomics (keys held, the sustain
pedal, velocities) and an interface reads, with no lock between them. It
was not connected to the widget.

The obvious first half is a queue: `manguebyte_core::spsc` from the editor
to the audio thread, carrying note-ons and note-offs. A queue has a fixed
capacity, so it either drops messages when full or makes the producer wait.
While the plugin is deactivated nothing drains it; a person playing the
editor's keyboard then fills it, and the message that is dropped may be the
note-off of a key still sounding when the plugin comes back. It also has
one producer, where a plugin may have several editors open at once (two
host windows, or the same plugin in two formats' views), and the widget
would have to own the producer, where `EditorSpec` builds a new widget tree
each time the editor opens.

## Decision

**1. Keys played on screen are a state the audio thread reads.**
`manguebyte_midi::keyboard::PlayedKeys` holds, for each of the 128 keys,
one 32-bit atomic word: the velocity it was last struck at (7 bits),
whether it is held (1 bit) and how many times it was struck (24 bits,
wrapping), plus a counter of changes. The interface `press`es and
`release`s keys; the audio thread calls `read` once per block with a
`HeardKeys`, a plain value of what it heard last time, and gets a note-on
or note-off message for each difference. Nothing fills up: however long the
audio thread does not read, the next read gives what changed in total, and
a key let go always ends with a note-off.

**2. Strikes are counted so that nothing short is lost.** A key pressed and
released between two reads has the same held bit before and after; only
its strike count has changed, so the reader hears a note-on and a note-off
together. A key released and struck again is heard as a note-off and a new
note-on. Several strikes between two reads are heard as one, which at the
rate of audio blocks (a few milliseconds) is below what a pointer or a
person can play. The velocity, the held bit and the count share one word so
that a reader never sees a strike without its velocity, or a key held
without its strike.

**3. The read is wait-free and costs one load when nothing changed.** The
audio thread reads the change counter first; if it is what it was, it
stops. Otherwise it reads the 128 words, compares each with what it heard
and calls back with the messages. There is no loop that retries, no lock
and no allocation; the writer side is a compare-and-swap loop on the
interface's thread only. Any number of readers can each keep their own
`HeardKeys`; `PlayedKeys::heard_now` starts a late reader from what is held
now, so it does not replay old strikes.

**4. The widget writes and reads both states; the plugin wires them.**
`PianoKeyboard::play_into(Arc<PlayedKeys>)` presses and releases the keys
it holds (from the pointer, the letters, Space and assistive technology) in
the shared state, as well as reporting them as `NoteEvent`s;
`PianoKeyboard::light_from(Arc<manguebyte_midi::keyboard::KeyboardState>)`
reads the keys sounding on any channel once per frame and draws again only
when they change. Dropping the widget (the editor closes) releases what it
holds, so the audio thread hears the note-offs. A plugin keeps both `Arc`s,
clones them into its `Editor` closure, and in `process` turns what it hears
into `Event::from_midi(0, message)` for its synth, the path the host's
notes take, and writes the host's notes and its own into the keyboard
state. Mangue Pluck does exactly that.

**5. The editor's notes start on the block's first frame.** The interface
has no clock shared with the audio, so a key's time within a block is not
known; the frame is the reader's choice, and Mangue Pluck uses frame 0.
Within one read, notes come in the order of their keys, not the order they
were played.

## Consequences

- An editor can play its plugin with no new machinery in the wrappers, no
  host involvement and no allocation on either side; with nobody playing it
  the audio thread makes one atomic load per block, and Mangue Pluck's
  output with the editor open and untouched is identical, sample for
  sample, to its output with no editor (`plugins/pluck/tests/editor.rs`).
- The keys lit include the host's notes and those kept by the sustain
  pedal, as `KeyboardState` defines sounding; they do not follow a synth's
  release tails.
- Notes played on screen are not sent to the host: a host recording the
  plugin's input does not record them, and they reach no other plugin.
  Sending them as the plugin's own MIDI output (`plugin::output`) is left
  for later ([TECH_DEBT](../TECH_DEBT.md) item 131).
- Timing within a block, release velocity, aftertouch and other
  expression from the screen are not carried; the word has no room for
  them, and none is needed for a keyboard played with a pointer.
- `KeyboardState` in `manguebyte-ui` (the widget's own polled state) and
  `KeyboardState` in `manguebyte-midi` (keys held and sounding, written by
  the audio thread) keep their names; documentation and examples import the
  latter under another name where both are used.
