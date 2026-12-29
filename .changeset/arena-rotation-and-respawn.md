---
default: patch
---

# Arena reads the rotation of a placement, and keeps region and round state right across a fall

A placement's `rotation` was refused as unsupported. `kepler-content` now reads it into `Placement::rotation`, and arena turns each goblin to face that way at the start, so its sight cone points where the level says. Arena refuses a rotation that faces straight up or down.

Who falls now leaves every region in that tick, with the regions' effects. A hero who stands up where it fell enters again and gets them. The hero no longer stands up after the round has ended, so a round won while it waits keeps `Round.Won`.
