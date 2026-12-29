---
default: minor
---

# Abilities can wait for the server's validation before they commit

An ability whose `async_validation` is `required` doesn't commit when its checks pass. The authority starts it with `validation::start`, under an attempt ID, and it waits: it pays nothing, starts no cooldown and holds no owned tags, but no other attempt of its grant can start. `validation::resolve` commits it if the result is a success before its deadline and its checks still pass. Otherwise it is rejected. `validation::expire` rejects the attempts whose deadline has passed, in deadline order. `validation::cancel`, an ungrant and `validation::teardown` end it with `Cancelled`, in the order the attempts started.

`activate` and `prediction::serve` refuse such an ability with `NotActivated::AwaitsValidation`. A client predicts it only if it is marked `predicted`.
