---
default: minor
---

# An agent can ask the project's owner for a block

A new request, `askBlock`, asks for a block by its name and says why. It changes no file: the hub keeps it as a task with the new field `block`, and the answer `blockAsked` holds that task. The protocol is now version 11.
