---
default: patch
---

# `fields` says the values that a condition asks, and the caps of attributes

`fields` now says a value that a rule asks, such as `durationPolicy` must be "HasDuration" when an effect has `expirationEffects`. For an `AttributeSet` it says that the engine holds a value between `min` and `max` without an error. A playtest whose expected value lies beyond a bound now says which bound holds it, such as `held at the maximum 100 by MaxHealth`.
