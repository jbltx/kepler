---
default: minor
---

# An ability picks its target by tags

The task `ApplyEffectToTarget` takes `requireTags` and `excludeTags`, as UGAS §10.8 defines them. A target needs all of the first, and has none of the second. The nearest one that fits is hit, so one that the tags drop no longer stands in the way of the next. A target that the activation names is still the only candidate: if its tags drop it, nobody is hit.
