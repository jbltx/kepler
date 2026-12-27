---
default: minor
---

# The log can hold conflicts and playtests without a result

Three new log entries: `conflicted` for an edit or submit that ran into a conflict, `unfinished` for a playtest that crashed, took too long or found no game, and `submitStopped` for a submit that ended for such a reason, or because its playtests together took too long. Logs from before still read.
