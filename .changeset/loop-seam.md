---
default: patch
---

# A step across the end of a loop is measured as one

In a clip that loops, a planted foot whose step crosses the end of the clip now has one window, written from late to early, such as `[1.8, 0.2]`. `Model::measure` checks it against one starting point, so a jump at the seam shows. Clips that play once, such as a cast, a hit or a death, no longer join short contacts at their two ends. A marker file may give a window from late to early only for a clip that loops.
