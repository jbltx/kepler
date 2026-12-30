---
default: patch
---

# A prediction that resumes after a wait grants no ability and runs nothing it can't predict

On a predicting client, an effect that starts later, after a `WaitDelay` or a queue, no longer grants abilities before the authority's State brings them. A prediction whose ability would run a calculation that isn't predictable after a wait, or in a periodic effect, is now declined as `Declined::Unpredictable` at once.
