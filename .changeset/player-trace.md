---
default: minor
---

# `kepler-player --join --trace` says how long inputs take to show

Every 5 seconds it writes a line to stderr: the delay from an input to the snapshot that shows it, the frame time, how many ticks an input goes ahead of the newest snapshot, and how many inputs still wait to show. If the delay grows the longer a run goes, the lines say which part grows.
