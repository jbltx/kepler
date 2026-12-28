---
default: patch
---

# Loops close their seam, and a step across it is measured as one

`Model::close_loop` blends the last moments of a looping clip towards its first pose, so it ends where it starts without a pop. The player does this at load for idle, walk and run. Arena's hero ran with a 6 cm jump of its right foot each time round.

In a clip that loops, a planted foot whose step crosses the end of the clip now has one window, written from late to early, such as `[1.8, 0.2]`. `Model::measure` checks it against one starting point, so a jump at the seam shows. Clips that play once, such as a cast, a hit or a death, no longer join short contacts at their two ends. A marker file may give a window from late to early only for a clip that loops.
