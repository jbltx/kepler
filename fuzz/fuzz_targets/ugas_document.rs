#![no_main]

libfuzzer_sys::fuzz_target!(init: kepler_fuzz::seeds_if_asked("ugas_document"), |data: &[u8]| {
    kepler_fuzz::ugas_document(data);
});
