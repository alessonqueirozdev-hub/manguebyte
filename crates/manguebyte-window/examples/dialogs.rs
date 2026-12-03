//! Opens an application window and shows the system's three file dialogs
//! from it, one after the other, printing what the person chose.
//!
//! ```text
//! cargo run -p manguebyte-window --example dialogs [starting folder]
//! ```
//!
//! This is for a person to run on their desktop: it opens real dialogs and
//! waits for someone to answer them (on Linux through the desktop portal,
//! ADR 0030; no test can click one). Cancel each to go on to the next. It
//! prints what each call returned, or why it failed, and exits with 0.

use std::process::ExitCode;

use manguebyte_gfx::Size;
use manguebyte_window::{
    App, AppWindowOptions, Event, FileDialog, Handled, TimerId, WindowCx, WindowError,
};

const START: TimerId = TimerId(1);

fn show(cx: &WindowCx<'_>) {
    let mut audio = FileDialog::new();
    if let Some(folder) = std::env::args_os().nth(1) {
        audio = audio.in_folder(folder);
    }
    let audio = audio
        .with_title("Pick some audio")
        .with_filter("Audio", ["wav", "flac"])
        .with_filter("Everything", [""; 0])
        .multiple();
    println!("open_files   -> {:?}", cx.open_files(&audio));
    let folder = FileDialog::new().with_title("Pick a folder");
    println!("pick_folder  -> {:?}", cx.pick_folder(&folder));
    let save = FileDialog::new()
        .with_title("Save the organ")
        .with_filter("Organ", ["mborgan"])
        .with_file_name("my organ");
    println!("save_file    -> {:?}", cx.save_file(&save));
}

fn main() -> ExitCode {
    let app = match App::new() {
        Ok(app) => app,
        Err(WindowError::Unsupported(_)) => {
            println!("SKIP: no application windows on this system yet");
            return ExitCode::SUCCESS;
        }
        Err(why) => {
            println!("CANNOT: {why}");
            return ExitCode::from(2);
        }
    };
    let options = AppWindowOptions::new("File dialogs", Size::new(320.0, 120.0));
    let opened = app.open_window(options, |cx: &WindowCx<'_>, event| {
        if event == Event::Timer(START) {
            cx.kill_timer(START);
            show(cx);
            cx.close();
        }
        Handled::Yes
    });
    match opened {
        Ok(window) => {
            window.set_timer(START, 50).expect("a timer");
            let _ = app.run();
            ExitCode::SUCCESS
        }
        Err(why) => {
            println!("CANNOT: {why}");
            ExitCode::from(2)
        }
    }
}
