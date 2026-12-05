# manguebyte-host

Plugin hosting for the Manguebyte Audio Framework: load CLAP, VST 3, LV2 and Audio Unit plugins and run them as processors.

Part of the [Manguebyte Audio Framework](https://github.com/alessonqueirozdev-hub/manguebyte). Most projects depend on
[`manguebyte`](https://crates.io/crates/manguebyte), which gathers every part
under one name; depend on this crate directly to use only this part.

It loads plugins made by anyone and runs them as processors, through one
interface for all four formats (`any`), with every event on its frame and
nothing allocated while processing. The thread rules are types: the
main-thread half of a CLAP or VST 3 plugin or an Audio Unit cannot be sent
to another thread. LV2 bundles are read with the crate's own Turtle
reader, which runs no code.

Audio Units (version 2, feature `au`) are found in the system's registry
(`AudioComponentFindNext`) and made through AudioToolbox on macOS, or made
in process from a component's factory function on any system. The host
sets their stream formats, longest slice and channels, feeds the main
input and the sidechain through render callbacks, schedules parameter
changes (`AudioUnitScheduleParameters`) and MIDI (`MusicDeviceMIDIEvent`)
on their frames, answers the transport callbacks for each slice, reads
latency and tail, keeps state as the XML of `ClassInfo`, and bypasses.
The framework's example plugins hosted as Audio Units sound the same, bit
for bit, as with no host; through AudioToolbox that is checked by the
macOS job of continuous integration, against the installed components.

`scan` finds the plugins installed on a system and lists each CLAP and
VST 3 file, and each unit of an AU bundle, in a process of its own with a
time limit, so one that crashes or hangs is reported and the host goes
on, with a cache of what it found.

The editors of CLAP and VST 3 plugins open inside a window the
application owns, through the same methods for both formats: open in a
parent window, resize, rescale, close. What an editor asks for (a new
size, to be shown or hidden) comes back from `pump`, which also runs its
timers, and an edit made in it reaches the hosted processor. This is
tested in real Win32 windows, and on Linux in X11 windows on a virtual
X server (the application's loop watches the descriptors the editor asks
for), and on macOS in views of a window on CI's runner, drawn into bitmaps;
no DAW, and no Retina display.

The notes and MIDI a hosted plugin sends are read on their frames in all
four formats, and `any::AnyProcessor` hands them over in one type
whatever the format; LV2 and AU plugins send MIDI 1.0.

A plugin's output buses after the main one, such as an organ's divisions
on their own outputs, are read with each format's processor's
`process_with_aux`, into buffers the caller owns, and switched before
activation: CLAP ports through `audio-ports-activation`, VST 3 buses
through `activateBus`, LV2 port groups by leaving their optional ports
unconnected; an Audio Unit's elements are all rendered, each with the
main output's time stamp.

Not yet: the editors of LV2 and AU plugins, MIDI 2.0 out of hosted LV2
and AU plugins, Audio Units version 3 as such, auxiliary buses through
`any` and the graph, and runs against plugins from other vendors.

Documentation: <https://docs.rs/manguebyte-host>

## Licence

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.
