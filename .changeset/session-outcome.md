---
default: minor
---

# The runtime reports a reset and an outcome

A block system says that the world started again with `Tick::reset`, and sets an outcome, such as
`won` for some players, with `Tick::set_outcome`. Both are resources of the world, so a replay holds
them. `Runtime::session` gives them to a HUD as the number `session.resets` and the flags
`session.outcome`, `session.outcome.<label>` and `session.outcome.mine`. A system that writes a
wrong one changes nothing there, and the runtime names it.
