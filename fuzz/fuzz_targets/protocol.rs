#![no_main]

libfuzzer_sys::fuzz_target!(init: kepler_fuzz::seeds_if_asked("protocol"), |data: &[u8]| {
    kepler_fuzz::protocol(data);
});
