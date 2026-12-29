---
default: patch
---

# Closing a loop works for cubic and step channels, and looping marker windows are checked at both ends

`Model::close_loop` now closes a cubic-spline channel that ends before the clip, and blends a cubic channel along its whole curve, not only at its keys. A step channel holds the first value over its last step before the seam. A marker window across the seam of a looping clip must have both ends in the clip.
