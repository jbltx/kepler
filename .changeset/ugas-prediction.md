---
default: minor
---

# The owning client of an entity predicts its abilities

`kepler_ugas::prediction` follows UGAS §13.4–§13.8 and §8.8.4. `predict` gives each request a `PredictionKey`, with Bases 1, 2, 3, … in each epoch, and applies the activation at once with the stream of its Seed and Sub. The request stays pending until the authority answers with an `Update`: its outcomes and its `State` of the entity, from `capture`. `update` installs that State and replays on the owner alone the predictions it doesn't hold yet, so a confirm keeps the speculation and a reject leaves only what the server sent. An invalid update discards the speculation until a valid one comes. `serve` runs a request on the authority with the same stream.

Not yet: requests with dependent nodes, the prediction window, effects on other entities and overlays, local cancellation, reconnection, cue unwinding and the behavior corpus of UGAS. Those requests go to the authority unpredicted.
