#[cfg_attr(target_arch = "wasm32", link(wasm_import_module = "env"))]
unsafe extern "C" {
    fn roll() -> f64;
}

#[unsafe(no_mangle)]
pub extern "C" fn loot(luck: f64) -> i32 {
    let mut weights = [50.0f64, 30.0, 15.0, 4.0, 1.0];
    for w in &mut weights[2..] {
        *w *= 1.0 + luck;
    }

    let mut sum = 0.0f64;
    for w in &weights {
        sum += *w;
    }

    let mut r = unsafe { roll() } * sum;
    for (i, w) in weights.iter().enumerate() {
        if r < *w {
            return i as i32;
        }
        r -= *w;
    }
    4
}
