---
default: minor
---

# UGAS draft.42: timeouts in one order across all controllers

Kepler now follows UGAS 1.0.0-draft.42.

- `kepler_ugas::validation::expire` takes no entity any more. It rejects the due attempts of every entity, by deadline and then in the order they entered `PendingConfirmation`, and returns each with its owner. Which entity owns an attempt, and when its controller was made, play no part (§8.8.1).
- An update whose `checkpoint` is a frame the client hasn't stepped is refused with the new `InvalidUpdate::CheckpointBeyondClientFrame`, "checkpoint frame beyond client frame". `CheckpointAhead` is left for a State later than the client's time.
