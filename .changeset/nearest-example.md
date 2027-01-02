---
default: patch
---

# An example system rolls bodies toward the nearest one they see

`sdk/examples/nearest` rolls each body tagged `Seeker` toward the nearest body tagged `Sought` that it sees. It only asks the engine where bodies are, what is near and what each sees, and sets velocities. Cooked for the wasm sandbox, it gives the state hashes of native code.
