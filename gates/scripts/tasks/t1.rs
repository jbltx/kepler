#[cfg_attr(target_arch = "wasm32", link(wasm_import_module = "env"))]
unsafe extern "C" {
    fn attr(e: i32, i: i32) -> f64;
    fn set_attr(e: i32, i: i32, v: f64);
}

const HP: i32 = 0;
const SHIELD: i32 = 2;
const ARMOR: i32 = 3;

#[unsafe(no_mangle)]
pub extern "C" fn mitigate(target: i32, raw: f64) -> f64 {
    let (hp, shield, armor) =
        unsafe { (attr(target, HP), attr(target, SHIELD), attr(target, ARMOR)) };

    let d = raw * 100.0 / (100.0 + armor);
    let absorbed = d.min(shield);
    let rest = d - absorbed;
    let new_hp = (hp - rest).max(0.0);

    unsafe {
        set_attr(target, SHIELD, shield - absorbed);
        set_attr(target, HP, new_hp);
    }
    hp - new_hp
}
