---
default: minor
---

# Scripts run in a browser with the same limits

If the engine itself runs as wasm, `kepler-script` runs scripts with the browser's own WebAssembly engine, through the small file `web.mjs`. Results, errors, limits and state hashes are the same as in the editor. The engine now counts instructions and nested calls inside the script's wasm. A recursion that goes too deep ends with the new error `TooDeep`, at the same call on every machine. `Machine` is a new error for a machine that has too little memory or stack. `Script::load` loads a script without blocking, so load all scripts before the first tick.
