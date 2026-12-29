---
default: minor
---

# A predicting owner waits at its baseline until the next update

While a client of `kepler_ugas::prediction` isn't ready, after its window closed or after an update it couldn't use, its owner shows the confirmed state and nothing of it runs. `advance` and `settle` skip it, and what it has due moves along with the clock. Before, its periodic effects and its timers kept running ahead of the baseline. When the window closes, the baseline is now shown as it was, with nothing of the time since run.

`ActiveEffect` now has `start`, `age` and `executions`, so a game can tell how far a periodic effect is into its period.
