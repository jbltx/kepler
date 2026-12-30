---
default: minor
---

# A rollback sends only the net cue changes, and a prediction that meets a calculation it can't predict is unwound

A reject, an expired window or a resynchronization now sends `Remove` for a looping cue that the
prediction added, and `Add` for one that the authority's State brings: only where the cue count went
from 0 to more, or back. A rollback and its replay send no other cue.

A `Calculation` may now say that a client can't predict it, with `predictable() -> false`. The cost
check of a predicting client skips it. A prediction whose activation runs one is unwound, at once or
at a replay, with `Declined::Unpredictable`: nothing of it stays, and it isn't replayed again.
