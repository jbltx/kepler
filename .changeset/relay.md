---
default: minor
---

# A relay forwards packets between peers that can't reach each other

`kepler relay serve` runs it, and `deploy/Dockerfile.relay` builds its container. A peer joins a room through `kepler_relay::Peer`, a `Transport`, and sends to one peer or to all. The relay reads only the room and the peer, and limits how much each peer sends.
