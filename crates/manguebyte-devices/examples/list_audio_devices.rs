//! Lists the audio hosts, the audio devices and the MIDI ports of this
//! machine, with the identifiers the hardware tests take
//! (`MANGUEBYTE_WASAPI_DEVICE`, `MANGUEBYTE_WASAPI_INPUT_DEVICE`).
//!
//! Only identifiers and names are read: no device is opened or asked what it
//! supports. See `docs/HAND_TESTS.md`.
//!
//! ```text
//! cargo run -p manguebyte-devices --example list_audio_devices
//! ```

use manguebyte_devices::DeviceManager;

fn main() {
    let manager = DeviceManager::new();
    println!("Audio hosts:");
    for host in manager.hosts() {
        println!(
            "  {}{}",
            host.name,
            if host.is_default { "  (default)" } else { "" }
        );
    }
    match manager.devices() {
        Ok(devices) => {
            println!("\nAudio outputs:");
            for device in &devices.outputs {
                let default = devices.default_output.as_deref() == Some(device.id.as_str());
                println!(
                    "  {}{}\n      id: {}",
                    device.name,
                    if default { "  (default)" } else { "" },
                    device.id
                );
            }
            println!("\nAudio inputs:");
            for device in &devices.inputs {
                let default = devices.default_input.as_deref() == Some(device.id.as_str());
                println!(
                    "  {}{}\n      id: {}",
                    device.name,
                    if default { "  (default)" } else { "" },
                    device.id
                );
            }
            println!("\nMIDI inputs:");
            for port in &devices.midi_inputs {
                println!("  {}\n      id: {}", port.name, port.id);
            }
            println!("\nMIDI outputs:");
            for port in &devices.midi_outputs {
                println!("  {}\n      id: {}", port.name, port.id);
            }
        }
        Err(error) => {
            eprintln!("cannot list the devices: {error}");
            std::process::exit(1);
        }
    }
}
