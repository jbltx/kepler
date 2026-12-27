---
default: patch
---

# Check a native replay in the browser

`kepler replay check` now shows the state hash at the end of the run. Drop a replay on the web page of `node apps/player/web/run.mjs`, and it plays the run again as wasm and shows the same line, with the same hash.
