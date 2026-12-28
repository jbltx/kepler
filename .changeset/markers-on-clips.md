---
default: minor
---

# Clips carry markers, and a walk plays as fast as the character goes

A clip now has markers: points on bones that are `planted`, `reach` a target or `look` at one, in time windows. The planted feet come from the clip itself, and a JSON file beside a clip can add or change markers. A walk plays at the rate that keeps its planted feet still on the floor. `Model::measure` plays any clip at a speed and targets and says how far each marker misses, and `cargo xtask anim` prints that for arena's characters or for `--model <file>`.
