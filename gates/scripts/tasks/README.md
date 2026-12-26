# Five gameplay scripts

Engine functions available to every script:
- `attr(entity, index) -> f64`: read an attribute. `set_attr(entity, index, value)`: write one.
- `roll() -> f64`: next random number in [0, 1).
- `count() -> i32`: number of entities. Entities are 0 .. count()-1.
Attribute indexes: HP 0, MAXHP 1, SHIELD 2, ARMOR 3, X 6, Y 7, TEAM 10.
All results must be bit-for-bit deterministic. Do arithmetic in the order written here.

One file per task. Each exports exactly the named function(s). `tests/grade.rs` runs each file as wasm and as native
code, and compares both with its own version.

## t1: `mitigate(target: i32, raw: f64) -> f64`
Reduce first: `d = raw * 100 / (100 + ARMOR)`. The shield then absorbs up to its value. The rest reduces HP, never below 0.
Write SHIELD and HP back. Return the HP actually lost.

## t2: `chain(source: i32, first: i32, jumps: i32, damage: f64) -> f64`
Chain lightning. Hit `first` for `damage`. Then up to `jumps` times, jump from the last hit entity to the nearest entity
that is on a different TEAM than `source`, has HP > 0, was not hit yet in this call, and is at squared distance <= 900 from the last hit.
Tie: lowest entity index. Damage is multiplied by 0.7 before each jump. A hit does `HP = max(0, HP - damage)`.
Stop when nobody qualifies. Return the total HP actually lost, summed in hit order.

## t3: `loot(luck: f64) -> i32`
Weights are [50, 30, 15, 4, 1]. Entries 2, 3 and 4 have their weight multiplied by `(1 + luck)`.
Call `roll()` exactly once. Let `r = roll * (sum of weights, added left to right)`. Walk the entries in order: if `r < w` return the index, else `r = r - w`.
Return 4 if none matched.

## t4: `noise(x: i32, y: i32, seed: i32) -> f64`
All steps are unsigned 32-bit with wraparound. x, y and seed may be negative (two's complement).
`h = seed ^ (x * 374761393) ^ (y * 668265263)`; `h = (h ^ (h >> 13)) * 1274126177`; `h = h ^ (h >> 16)`; return `h / 4294967296` as f64.

## t5: `add_burn(entity: i32, dps: f64, duration: f64)` and `tick_burn(dt: f64) -> f64`
Burns persist between calls. Several burns may be on one entity. `tick_burn` goes through the burns in the order they were added.
For each: `s = min(dt, remaining)`, lose `dps * s` HP (HP never below 0), `remaining = remaining - s`.
Remove a burn when its remaining is <= 0 or its entity's HP is 0. Keep the order of the others. Return the total HP actually lost, summed in that order.
