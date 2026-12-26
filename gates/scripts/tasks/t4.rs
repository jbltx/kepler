#[unsafe(no_mangle)]
pub extern "C" fn noise(x: i32, y: i32, seed: i32) -> f64 {
    let mut h =
        (seed as u32) ^ (x as u32).wrapping_mul(374761393) ^ (y as u32).wrapping_mul(668265263);
    h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    h ^= h >> 16;
    h as f64 / 4294967296.0
}
