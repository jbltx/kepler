---
default: minor
---

# A program between an agent and the hub can report the calls it turned down

The new request `turnedDown` tells the hub that a tool call of `kepler mcp` never reached it, such as one with wrong arguments. The hub logs it as the event `turnedDown`, with the tool and the code, so that a retro can count it. The protocol is now version 9.
