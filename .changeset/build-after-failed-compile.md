---
default: patch
---

# `kepler build` builds again after a failed compile

Cargo can rewrite the lock file of the generated crate before it fails. `kepler build` now lists the files it made on that path too, so the next build replaces the lock file instead of refusing it as the user's.
