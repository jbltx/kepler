---
default: minor
---

# `Transport::send_latest` sends a message that a newer one may replace

`kepler-wire` sends a snapshot too large for a datagram this way. A transport may drop one that waits once a newer one comes. `send` on `Channel::Message` still delivers every message. The default sends it as any other message.
