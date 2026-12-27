---
default: minor
---

# The hub's log holds what changed, not whole documents

A small edit of a large document takes a few KB in the log at most, and not the whole document again. The hub has only the newest version of each document in memory, and finds the older ones in the log. A log from before this opens as it is. A hub from before this refuses a log that has such changes, so don't go back to one with the same log.

A `Disk` has a new method, `read_at`, that reads a part of a file.
