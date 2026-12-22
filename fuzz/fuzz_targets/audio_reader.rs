#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| manguebyte_fuzz::audio_reader(data));
