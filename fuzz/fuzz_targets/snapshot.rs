#![no_main]

libfuzzer_sys::fuzz_target!(init: kepler_fuzz::seeds_if_asked("snapshot"), |data: &[u8]| {
    kepler_fuzz::snapshot(data);
});
