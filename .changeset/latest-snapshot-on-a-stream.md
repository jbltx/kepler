---
default: patch
---

# A server no longer slows down over hours when snapshots don't fit a datagram

A snapshot too large for a datagram now waits for the one before it on the same connection, and a newer one replaces it. Before, each went on a stream of its own at once: behind a slow peer they piled up by the thousand, and old ones arrived late. `socket::Connection::sending` says how many messages are still going out.
