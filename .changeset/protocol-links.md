---
default: minor
---

# An edit and a submit can link to what led to them

The protocol is at version 4, so clients and hubs from before don't work with these. `Edit`, `Request::Submit` and `Event::Merged` have `links`, as `Say` does. A link can now lead to a thread, a decision, a task, or the script of a playtest that came with its call. `Event::Merged` also names the workspace that was submitted. The hub refuses such links until it can keep them.
