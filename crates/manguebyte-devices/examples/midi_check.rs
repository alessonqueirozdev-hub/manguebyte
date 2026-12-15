//! A guided check of a MIDI keyboard (or any MIDI input port): it asks for
//! one gesture at a time, reports what arrived, and ends with a list of what
//! it saw and what it did not. See `docs/HAND_TESTS.md`.
//!
//! ```text
//! cargo run -p manguebyte-devices --example midi_check            # the first port
//! cargo run -p manguebyte-devices --example midi_check -- 2       # the third port
//! cargo run -p manguebyte-devices --example midi_check -- "Arturia"  # a name or id containing this
//! ```
//!
//! Nothing is sent to any device, and nothing is played.

use std::time::{Duration, Instant};

use manguebyte_devices::midi::{MidiInput, MidiInputMessage, midi_input_ports};
use manguebyte_midi::MidiMessage;

/// What one stage asks for and recognises.
struct Stage {
    ask: &'static str,
    name: &'static str,
    seen: usize,
    needed: usize,
    optional: bool,
}

fn main() {
    let ports = match midi_input_ports() {
        Ok(ports) => ports,
        Err(error) => {
            eprintln!("cannot list the MIDI ports: {error}");
            std::process::exit(1);
        }
    };
    println!("MIDI input ports:");
    for (index, port) in ports.iter().enumerate() {
        println!("  {index}: {}  [{}]", port.name, port.id);
    }
    let wanted = std::env::args().nth(1);
    let port = match &wanted {
        None => ports.first(),
        Some(text) => text
            .parse::<usize>()
            .ok()
            .and_then(|index| ports.get(index))
            .or_else(|| {
                ports
                    .iter()
                    .find(|p| p.name.contains(text.as_str()) || p.id.contains(text.as_str()))
            }),
    };
    let Some(port) = port else {
        eprintln!("\nNo MIDI input port to open. Plug the keyboard in and run this again.");
        std::process::exit(1);
    };
    println!(
        "\nOpening {:?}. Keep your hands on the keyboard.\n",
        port.name
    );
    let (_connection, mut receiver) = match MidiInput::open(&port.id) {
        Ok(opened) => opened,
        Err(error) => {
            eprintln!("cannot open the port: {error}");
            std::process::exit(1);
        }
    };

    let mut stages = vec![
        Stage {
            ask: "Press and release any key, three times",
            name: "note on and off",
            seen: 0,
            needed: 3,
            optional: false,
        },
        Stage {
            ask: "Press one key very softly, then very hard",
            name: "velocity (soft and hard keys differ)",
            seen: 0,
            needed: 2,
            optional: false,
        },
        Stage {
            ask: "Move the pitch wheel up, then down, then let it go",
            name: "pitch bend (both directions)",
            seen: 0,
            needed: 2,
            optional: false,
        },
        Stage {
            ask: "Move the modulation wheel (controller 1) from one end to the other",
            name: "controller 1 over a range",
            seen: 0,
            needed: 2,
            optional: false,
        },
        Stage {
            ask: "Press and release the sustain pedal (controller 64)",
            name: "sustain pedal down and up",
            seen: 0,
            needed: 2,
            optional: true,
        },
        Stage {
            ask: "Press a key and then press harder into it (aftertouch)",
            name: "aftertouch",
            seen: 0,
            needed: 1,
            optional: true,
        },
        Stage {
            ask: "Play any key on another MIDI channel, if the keyboard can (channel 2 or higher)",
            name: "a channel other than 1",
            seen: 0,
            needed: 1,
            optional: true,
        },
    ];

    let (mut soft, mut hard) = (false, false);
    let (mut bend_up, mut bend_down) = (false, false);
    let (mut cc1_low, mut cc1_high) = (false, false);
    let (mut sustain_on, mut sustain_off) = (false, false);
    let mut notes_on = 0_usize;
    let mut notes_off = 0_usize;
    let mut late = Duration::ZERO;
    let mut total = 0_usize;

    for index in 0..stages.len() {
        println!(
            "[{}/{}] {}{}",
            index + 1,
            stages.len(),
            stages[index].ask,
            if stages[index].optional {
                "  (optional: wait 20 s to skip)"
            } else {
                ""
            }
        );
        let started = Instant::now();
        let deadline = started + Duration::from_secs(if stages[index].optional { 20 } else { 40 });
        while Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
            let block = Instant::now();
            receiver.read(240, 48_000.0, |frame, message| {
                total += 1;
                // `frame` is where the message falls in a 240-frame block read
                // every 5 ms; it should never be past the block's end.
                late = late.max(Duration::from_secs_f64(f64::from(frame) / 48_000.0));
                let MidiInputMessage::Channel(message) = message else {
                    return;
                };
                println!("    {message:?}");
                match message {
                    MidiMessage::NoteOn {
                        velocity, channel, ..
                    } => {
                        notes_on += 1;
                        soft |= velocity < 40;
                        hard |= velocity > 100;
                        if channel != 0 {
                            stages[6].seen += 1;
                        }
                    }
                    MidiMessage::NoteOff { channel, .. } => {
                        notes_off += 1;
                        if channel != 0 {
                            stages[6].seen += 1;
                        }
                    }
                    MidiMessage::PitchBend { value, .. } => {
                        bend_up |= value > 2000;
                        bend_down |= value < -2000;
                    }
                    MidiMessage::ControlChange {
                        controller: 1,
                        value,
                        ..
                    } => {
                        cc1_low |= value < 20;
                        cc1_high |= value > 107;
                    }
                    MidiMessage::ControlChange {
                        controller: 64,
                        value,
                        ..
                    } => {
                        sustain_on |= value >= 64;
                        sustain_off |= value < 64;
                    }
                    MidiMessage::ChannelPressure { pressure, .. }
                    | MidiMessage::PolyPressure { pressure, .. } => {
                        if pressure > 0 {
                            stages[5].seen += 1;
                        }
                    }
                    _ => {}
                }
            });
            let _ = block;
            stages[0].seen = notes_on.min(notes_off);
            stages[1].seen = usize::from(soft) + usize::from(hard);
            stages[2].seen = usize::from(bend_up) + usize::from(bend_down);
            stages[3].seen = usize::from(cc1_low) + usize::from(cc1_high);
            stages[4].seen = usize::from(sustain_on) + usize::from(sustain_off);
            if stages[index].seen >= stages[index].needed {
                println!("    -> seen\n");
                break;
            }
        }
        if stages[index].seen < stages[index].needed {
            println!("    -> not seen\n");
        }
    }

    println!("Result for {:?} ({total} messages in all):", port.name);
    let mut failed = false;
    for stage in &stages {
        let ok = stage.seen >= stage.needed;
        let word = if ok {
            "ok"
        } else if stage.optional {
            "not seen (optional)"
        } else {
            "NOT SEEN"
        };
        failed |= !ok && !stage.optional;
        println!("  {:<45} {word}", stage.name);
    }
    println!(
        "  the latest a message was placed in its block:  {:.2} ms",
        late.as_secs_f64() * 1000.0
    );
    std::process::exit(i32::from(failed));
}
