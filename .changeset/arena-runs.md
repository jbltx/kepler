---
default: minor
---

# Arena's hero and goblin run at their speed

A character runs instead of walking from the speed where its run plays nearer its own pace. The run plays at the stride's rate, about 1.3 for the hero and 1.1 for the goblin, where the walk played 7.5 and 16 times as fast. `Doing::Running` picks a model's `run` clip and falls back to its walk. Planted feet are now found in fast clips and across a loop's end.
