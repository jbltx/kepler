---
default: patch
---

# Retro and audit show more of what decided a value

- `retro` counts the tool calls that `kepler mcp` turned down itself, such as a `block` with wrong arguments, by their tool.
- `retro` no longer counts a closing word as unanswered: the last message to an agent who wrote in the thread before, or one before a merge that links the thread.
- `retro` notes a thread that began on a value while another thread on it was open.
- `audit #N` of an entry that made no revision shows that entry.
- `audit` shows the whole thread of a message that links the value, also the replies after the edit, until the next change.
