use std::cell::RefCell;

#[cfg_attr(target_arch = "wasm32", link(wasm_import_module = "env"))]
unsafe extern "C" {
    fn attr(e: i32, i: i32) -> f64;
    fn set_attr(e: i32, i: i32, v: f64);
}

const HP: i32 = 0;

struct Burn {
    entity: i32,
    dps: f64,
    remaining: f64,
}

thread_local! {
    static BURNS: RefCell<Vec<Burn>> = const { RefCell::new(Vec::new()) };
}

#[unsafe(no_mangle)]
pub extern "C" fn add_burn(entity: i32, dps: f64, duration: f64) {
    BURNS.with(|burns| {
        burns.borrow_mut().push(Burn {
            entity,
            dps,
            remaining: duration,
        })
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn tick_burn(dt: f64) -> f64 {
    let mut total = 0.0f64;
    BURNS.with(|burns| {
        // retain_mut visits each burn once, in insertion order.
        burns.borrow_mut().retain_mut(|burn| {
            let s = dt.min(burn.remaining);
            let hp = unsafe { attr(burn.entity, HP) };
            let new_hp = (hp - burn.dps * s).max(0.0);
            unsafe { set_attr(burn.entity, HP, new_hp) };
            total += hp - new_hp;
            burn.remaining -= s;
            burn.remaining > 0.0 && new_hp > 0.0
        });
    });
    total
}
