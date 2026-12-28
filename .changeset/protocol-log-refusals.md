---
default: minor
---

# The log can hold refused calls

A new log entry, `refused`, names a call that the hub turned down: its kind of request, its code and the path it was about, if there is one. It has no request body and no message. A submit that a failed playtest turned down has no code. `Request::asked` gives the kind of a request. The protocol is now version 7, because older peers can't read the new entry. Logs from before still read.
