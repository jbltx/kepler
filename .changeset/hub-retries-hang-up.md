---
default: patch
---

# A hub on another machine that hangs up before TLS gets two more tries

`kepler hub` commands and `kepler mcp` connect again when the hub closes the connection before the WebSocket begins, at most three times in all. It heard no request then. A bad network or one of the hub's limits did that now and then, and the command failed with "can't reach the hub: unexpected end of file".
