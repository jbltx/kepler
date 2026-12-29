---
default: patch
---

# `--bench --cpu` keeps the processor time of threads that ended

`kepler-render-samples --bench --cpu` read the time of each thread that was running, so a thread that ended between two readings took its time with it. A frame could then look faster than it was, or take less than no time. It now reads the processor clock of the whole program.
