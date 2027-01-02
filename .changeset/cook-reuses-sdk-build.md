---
default: patch
---

# A script crate cooks again sooner

Cook no longer writes its build workspace anew at each cook. It keeps the files that didn't change, with their dates, and removes the rest, so Cargo reuses what it built of the SDK. A second `kepler play` of an unchanged script crate spends about a second less in its build.
