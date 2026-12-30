---
default: minor
---

# A client predicts abilities that hit other entities

`prediction::predict` now predicts an ability that applies an effect to another entity: the client changes nothing there, and `prediction::overlays` lists what the node applied, keyed by its Base and Sub, for the presentation. An overlay goes with its speculation: on a confirm, a reject, a local cancel, the end of the window or a resync. It still draws its seed from the activation stream (UGAS §13.8.4).

The client also predicts abilities with effects marked `Gameplay.Effect.AuthoritativeOnly`, effects that grant abilities and effects with expiration effects (UGAS §13.7). It refuses an `AuthoritativeOnly` effect and predicts the rest, a refused cost or cooldown included. A predicted effect grants no ability, and a client applies no expiration effect: the authority's State brings them.

An ability that applies an effect to another entity after it has waited still goes to the authority unpredicted.
