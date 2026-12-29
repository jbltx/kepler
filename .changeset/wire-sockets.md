---
default: minor
---

# `kepler-wire` talks over real sockets, natively and in a browser

`kepler_wire::socket` runs WebTransport through wtransport. A server binds a `Listener`, which makes a self-signed certificate at start, and a native client calls `connect` with the certificate's SHA-256. In wasm32, `kepler_wire::browser::connect` uses the browser's own `WebTransport`. Each connection is a `Transport`, so `Server` and `Client` use it as they use the network simulator.

A client now drops a snapshot that arrives before its welcome without a word. A datagram may overtake the welcome on a real network.
