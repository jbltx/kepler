---
default: minor
---

# Particle effects from documents, checked against their targets

The new crate `kepler-vfx` reads an effect from a TOML document: spawn rate and bursts, named
modifiers for how particles start, change and look, and expressions such as `random(0.5, 1.0)` or
`size * (1 - ratio)`. It simulates the effect in compute shaders and draws billboards, sorted back
to front when they blend by alpha.

An effect declares targets in numbers, such as its duration, height, colours and share of the
screen. `kepler_vfx::measure` runs it from its seed without a screen, `check` names each missed
target with a field to change, and `Report::summary` says the run in one line. Errors in a document
name the field and a fix. The render samples have a new one, `particles`. See
`docs/render/effects.md`.
