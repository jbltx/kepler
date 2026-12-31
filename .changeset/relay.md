---
default: minor
---

# A relay forwards packets between peers that can't reach each other

`kepler relay serve` runs it, and `deploy/Dockerfile.relay` builds its container. A peer joins a room through `kepler_relay::Peer`, a `Transport`, and sends to one peer or to all, reliable messages of up to 16 MiB too. The relay reads only the room and the peer, and limits how much each peer sends, how far a receiver may fall behind, and how long a connection may wait to join. `kepler_wire::socket::Connection::unsent` says how many bytes a connection still has to write.
