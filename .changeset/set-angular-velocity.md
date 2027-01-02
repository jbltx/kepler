---
default: minor
---

# A system sets how fast a body spins

`Tick::set_angular_velocity` sets the spin of a dynamic body, in radians per second about each axis, up to 47. With `set_velocity` to zero, a body put back at a spawn starts still. Physics has `set_angular_velocity` and `angular_velocity` underneath. Setting the spin of an entity without a body fails with "entity … has no body", and the spin of a static body can't be set.
