---
default: major
---

# A system removes one effect by its handle

`Tick::apply_effect` gives the handle of the effect's instance, an `EffectHandle`, or `None` where it gave `false`. `Tick::remove_effect_by_handle` removes just that instance and leaves the others of the same effect, through the UGAS runtime. A handle that the entity no longer has, because its instance ended or went, fails with an error that names the system. Removing by name stays.
