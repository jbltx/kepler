#![no_main]

libfuzzer_sys::fuzz_target!(init: kepler_fuzz::seeds_if_asked("replay"), |data: &[u8]| {
    kepler_fuzz::replay(data);
});
