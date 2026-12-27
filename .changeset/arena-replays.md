---
default: minor
---

# Replays of arena

`kepler play --game arena --script <playtest>` records a run of arena and checks what the script expects, and `kepler replay check`, `branch`, `diff` and `why` work on it. `why` names the region behind an effect, such as the lava. A replay file now says which game it is of, so older files can't be read any more. A game has to give its `NAME`.
