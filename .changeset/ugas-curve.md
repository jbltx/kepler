---
default: patch
---

# A curve between very large numbers has a value

In `kepler-ugas`, an effect failed if its level lay between two points of a curve that are very far apart, such as 0 and 1e308.
