---
default: patch
---

# `connect` tries the handshake again only when a frame got lost

A server that closes for another reason, such as `H3_EXCESSIVE_LOAD`, gets one handshake, not four.
