---
default: patch
---

# Cones keep their edge, and goblins stop where they should

- `overlap_cone` finds a target exactly on its edge, such as one at 90 degrees.
- `overlap_sphere` and `overlap_cone` give the right answer for very large and very small distances. Before, a square could overflow to infinity or underflow to 0.
- In arena, a goblin stops at its `Reach`, also when it is fast. It no longer chases somebody who died since it last looked. When its awareness effect runs out, the next look applies a new one. Before, the goblin stayed aware without the effect.
- The goblin's claw rests 1.5 s after a hit, as meant. Its cooldown starts when the claw starts, so it is now 1.9 s: 0.4 s of wind-up, then 1.5 s.
