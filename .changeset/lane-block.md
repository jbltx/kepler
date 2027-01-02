---
default: minor
---

# A block for units that walk and jump along a line

The new block `lane` keeps each unit with a `lane_line` on that line, between its two ends. On the ground, the player who controls the unit walks it to both sides with `LaneWalk` and jumps with `LaneJump`, at its attributes `LaneSpeed` and `LaneJumpHeight`, through its physics body. The unit faces the one in its `lane_face`. Tags of the game, by default the moves block's `Move` and `MoveStop`, keep it turned, keep it still, or leave its velocity to others, so that a hit's push carries it along the line. It serves two units that face each other seen from the side, a side-scroller or a runner.
