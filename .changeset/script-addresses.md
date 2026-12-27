---
default: patch
---

# Cook refuses a native script that reads addresses

A cast of a pointer or a function to a number, `{:p}`, and words such as `addr` differ in each run of a native build. Cook now refuses them.
