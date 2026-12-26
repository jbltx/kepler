#[cfg_attr(target_arch = "wasm32", link(wasm_import_module = "env"))]
unsafe extern "C" {
    fn attr(e: i32, i: i32) -> f64;
    fn set_attr(e: i32, i: i32, v: f64);
    fn count() -> i32;
}

const HP: i32 = 0;
const X: i32 = 6;
const Y: i32 = 7;
const TEAM: i32 = 10;
const MAX_DIST_SQ: f64 = 900.0;

fn get(e: i32, i: i32) -> f64 {
    unsafe { attr(e, i) }
}

/// Damages the entity and returns the HP actually lost.
fn hit(e: i32, damage: f64) -> f64 {
    let hp = get(e, HP);
    let new_hp = (hp - damage).max(0.0);
    unsafe { set_attr(e, HP, new_hp) };
    hp - new_hp
}

/// Nearest valid target around `last`; the lowest index wins ties.
fn find_next(last: i32, team: f64, visited: &[i32]) -> Option<i32> {
    let lx = get(last, X);
    let ly = get(last, Y);
    let mut best: Option<(i32, f64)> = None;
    for e in 0..unsafe { count() } {
        if visited.contains(&e) || get(e, TEAM) == team || get(e, HP) <= 0.0 {
            continue;
        }
        let dx = get(e, X) - lx;
        let dy = get(e, Y) - ly;
        let dist_sq = dx * dx + dy * dy;
        if dist_sq <= MAX_DIST_SQ && best.is_none_or(|(_, b)| dist_sq < b) {
            best = Some((e, dist_sq));
        }
    }
    best.map(|(e, _)| e)
}

#[unsafe(no_mangle)]
pub extern "C" fn chain(source: i32, first: i32, jumps: i32, damage: f64) -> f64 {
    let team = get(source, TEAM);
    let mut visited = vec![first];
    let mut last = first;
    let mut damage = damage;
    let mut total = hit(first, damage);

    for _ in 0..jumps {
        let Some(next) = find_next(last, team, &visited) else {
            break;
        };
        damage *= 0.7;
        total += hit(next, damage);
        visited.push(next);
        last = next;
    }
    total
}
