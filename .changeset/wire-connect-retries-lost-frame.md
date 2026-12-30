---
default: patch
---

# `connect` tries the handshake again when wtransport loses a frame of it

wtransport 0.7 sometimes drops part of a SETTINGS frame that arrives in pieces, and the server then closes the handshake with `H3_FRAME_UNEXPECTED`. `kepler_wire::socket::connect` now tries again, up to 4 handshakes within its 10 s.
