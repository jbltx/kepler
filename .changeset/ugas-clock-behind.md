---
default: minor
---

# UGAS draft.41: times that don't fit the clock are refused

A snapshot whose UGAS clock lies far behind the world's tick, or whose effects have executions due before the clock, made the next tick catch up on all of it. Bytes from a replay or a peer could stall a world that way. Kepler now follows UGAS 1.0.0-draft.41, which settles this:

- `kepler_ugas::check` takes the expected time: `check(world, Some(Time::from_ticks(world.tick())))` for a world that ticks. It returns the new error `Unfit`. `Missing` holds the `MissingContent` it returned before. `Expected`, `Overdue` and `Window` say which time doesn't fit the clock.
- A document load and an advance refuse a record outside the clock's window with the new reason `Reason::ClockMismatch`, where they said `NotSupported` before. An advance also refuses a periodic effect that would run to where the clock stops, and a capture there is refused.
- An application of a periodic effect fails with the new `Rejected::Period` where the clock can't tell its executions apart (UGAS §9.1 test 6). Content with a period below 1/6000 s now loads, with a warning, and each application of it fails.
