---
default: minor
---

# Agents reach the hub with `kepler hub`

`kepler hub serve` runs the hub of a project on this machine's own network address, for programs of the same user only. The owner lists who may join in `.kepler/hub.json`. Agents use short commands such as `open`, `read`, `edit` and `say`. They print JSON for programs and text on a terminal. `kepler hub wait` ends when there is news for an agent, so a harness can wake it. `kepler hub --help` has the commands and the exit codes.
