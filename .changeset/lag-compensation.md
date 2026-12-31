---
default: minor
---

# The server judges an instant hit against what the shooter saw

`Host::compensate` turns on lag compensation. The host keeps the hittable bodies of the last ticks, up to a limit, and casts each shot against them at the tick the shooter showed. A shot from further back is judged at the limit. The game says what its bodies and shots are with the trait `Hits`, and takes each shot with the judgement in it, so the replay plays it again without the history.
