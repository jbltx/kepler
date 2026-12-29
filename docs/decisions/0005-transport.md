# 5. WebTransport for client and server

Date: 2026-12-29. Status: proposed.

## Question

Which transport carries Kepler's messages between a client and a server, natively and in a browser? Part 1 of [M3](../plan-m3.md) needs one server that a native client and a browser client both join. Part 2 adds peer-to-peer. A game sends inputs and snapshot deltas many times a second, so a lost packet must not hold back the ones after it.

## Decision

**Client and server: WebTransport, on QUIC over UDP.**

- **Server and native client:** the crate wtransport 0.7.2, which runs on quinn and rustls. One server endpoint serves both kinds of client.
- **Browser:** the browser's own `WebTransport`, through `web-sys`. The Rust side adds only bindings.
- **Messages:** datagrams for inputs and snapshot deltas, which are sent again or replaced anyway. A new unidirectional stream for each reliable message, so one loss delays only that message. One stream for the few messages that must keep their order, such as joining.
- **Certificates:** none to buy or install for local play. The server makes a self-signed ECDSA certificate at each start, valid 14 days, and the client checks its SHA-256 hash, given out of band. Firefox 153 accepted this in the trial.

**WebSocket** stays the fallback for a network that blocks UDP, or a browser without WebTransport. It isn't part of part 1.

**Peer-to-peer, part 2:** WebRTC data channels, unordered with no retransmits, through str0m natively. Only WebRTC connects two browsers. This page measures it, but part 2 decides.

The other candidate was plain UDP natively with WebRTC in the browser. Plain UDP is the fastest: 0.9 ms less at the median and one crate. But the server would then speak two protocols, and we would write reliability, encryption and congestion control for UDP ourselves. WebRTC needs offers, answers and ICE before it sends anything, and its reliable mode waited up to 1.3 s after a loss.

**One thing blocks it:** wtransport needs the crate octets, which is BSD-2-Clause. `gates/rules/deny.toml` doesn't allow that license. BSD-2-Clause lets a closed game use Kepler, as that list asks, but adding a license is the owner's call.

## Trial

Scratch crates outside the repository sent 64-byte messages at 60 Hz from a client to an echo server and timed each round trip. 1,800 messages make one run of 30 s. The machine has no root and no network namespaces, so `tc netem` was out. Instead a relay in user space sat between client and server. It delays each datagram by 20 ms each way, so a round trip takes at least 40 ms, and it drops 2% in each direction, seeded. A round trip then loses about 4%. The relay never reorders.

TCP can't pass through a UDP relay. For it, smoltcp 0.14's TCP ran over the relay, its IP packets carried in UDP datagrams. Its minimum retransmission timeout was set to Linux's 200 ms, and Nagle was off. Linux also has tail loss probes, which smoltcp lacks, so the real stack may do a little better. A WebSocket frame adds 2 to 14 bytes to a message and nothing to its timing.

The machine is a Linux VM with 32 cores, and other builds ran at the same time, with a load of 30 to 55. Times are in ms, the mean of three seeds, and the max of all three. Jitter is the mean change in round-trip time between two messages that arrived, as in RFC 3550. "Late" counts messages that came back more than 20 ms after the 40 ms floor. A message whose own packet was lost is late too, so about 4% is the least a reliable mode can do.

| 2% loss each way | Lost | p50 | p95 | p99 | Max | Jitter | Late |
|---|---|---|---|---|---|---|---|
| UDP | 4.0% | 41.4 | 42.7 | 44.7 | 59 | 0.5 | 0% |
| WebTransport datagrams | 4.0% | 42.3 | 43.5 | 44.9 | 49 | 0.5 | 0% |
| WebRTC, unordered, no retransmits | 3.8% | 42.2 | 43.7 | 45.4 | 55 | 0.5 | 0% |
| WebTransport, a stream per message | 0% | 42.4 | 46.0 | 93.9 | 152 | 4.8 | 4.2% |
| WebRTC, unordered, reliable | 0% | 42.2 | 44.8 | 135.6 | 1,268 | 11.2 | 3.8% |
| WebTransport, one stream | 0% | 42.4 | 85.2 | 102.0 | 156 | 5.0 | 11.8% |
| WebRTC, ordered, reliable | 0% | 42.7 | 469.9 | 772.1 | 1,285 | 9.6 | 24.2% |
| TCP (smoltcp), as under a WebSocket | 0% | 43.1 | 226.7 | 309.0 | 676 | 10.6 | 26.5% |

Without loss, every mode had a median of 41.5 to 42.6 and a p99 under 52.

**Head-of-line blocking** is the gap between "Late" and the 4% that were lost themselves. A reliable mode without order is late only for its own losses: 4.2% for a stream per message, 3.8% for WebRTC. One ordered stream holds back the messages behind each loss: 11.8% on QUIC, 24% on WebRTC, 26% on TCP. QUIC finds a loss within about one round trip. WebRTC's SCTP and TCP wait for a timeout more often, and SCTP's is never below 1 s, so its tail reaches 1.3 s.

**In Firefox 153**, headless on the same machine, a page on `http://localhost` ran the same test, 600 messages each, against the same servers and relay. All three transports connected. WebTransport used only the certificate's hash. WebRTC reached str0m with no STUN server and no certificate.

| Firefox, 2% loss each way | Lost | p50 | p95 | p99 | Late |
|---|---|---|---|---|---|
| WebTransport datagrams | 3.8% | 46 | 62 | 71 | 5.8% |
| WebRTC, unordered, no retransmits | 4.3% | 46 | 66 | 80 | 7.7% |
| WebTransport, one stream | 0% | 48 | 105 | 183 | 21.8% |
| WebRTC, ordered, reliable | 0% | 50 | 818 | 1,217 | 32.3% |

Without the relay, Firefox added 3 to 4 ms at the median to WebSocket, WebTransport and WebRTC alike, and 28 to 43 ms at the p99 on this busy machine. The browser clock has a resolution of 1 ms. The first test after the page loaded was slower each time, so a WebSocket test went first to warm it, and its numbers are left out.

**How much Rust.** Each echo server built in release for `x86_64-unknown-linux-gnu`, stripped. A native client takes the same crate as its server. The browser clients built for `wasm32-unknown-unknown` and went through `wasm-bindgen` 0.2.131, as the player's do. Each opens a connection, sends a message and reads the reply.

| | UDP, std | WebSocket: tungstenite 0.30 | WebTransport: wtransport 0.7.2 | WebRTC: str0m 0.26, aws-lc-rs |
|---|---|---|---|---|
| Crates, native | 1 | 28 | 109 | 83 |
| Server binary | 350 KB | 627 KB | 5.9 MB | 7.0 MB |
| Licenses allowed by `deny.toml` | yes | yes | no: octets is BSD-2-Clause | yes |
| A C compiler | no | no | yes, for ring | yes, for aws-lc-sys |
| Crates, browser | | 19 | 19 | 19 |
| `_bg.wasm`, gzipped | | 11 KB | 14 KB | 17 KB |
| In `web-sys` | | stable | needs `--cfg=web_sys_unstable_apis` | stable |

An empty `wasm-bindgen` module is 7 KB gzipped, so each browser client adds less than 10 KB. In a browser, the browser brings the whole stack.

**Browsers in 2026**, from MDN's compatibility data, not tested except Firefox:

| | Chrome | Firefox | Safari |
|---|---|---|---|
| WebSocket | yes | yes | yes |
| WebRTC data channels | yes | yes | yes |
| WebTransport | 97 | 114 | 26.4, March 2026 |
| `serverCertificateHashes` | 100 | 125; 153 tested | 26.4 |

**Without certificates.** WebSocket needs none on `ws://`, but a page on `https://` may only open `wss://`, which needs a certificate the browser trusts. WebRTC needs none: each side makes its own, and the offer and answer carry their fingerprints. WebTransport always uses TLS, but `serverCertificateHashes` accepts a self-signed ECDSA certificate valid at most 14 days, so a local server needs nothing installed. Native UDP needs nothing.

The code is on the branch [`trial/transport`](https://github.com/jbltx/kepler/tree/trial/transport), with the raw results.

## Not tested

- **Chrome and Safari.** Neither runs on this machine. A report says Safari 26.4 fails with some HTTP/3 servers ([h3#347](https://github.com/hyperium/h3/issues/347)). wtransport against Safari needs a test on a Mac before part 1 relies on it.
- **Linux's own TCP under loss**, and a WebSocket in a browser under loss. That needs `tc netem` and root. smoltcp stood in for it.
- **Real networks**, with NAT, reordering and jitter of their own. The relay only delays by a fixed time and drops.
- **Clean build times.** Other builds loaded the machine too much to compare them.
- **Many clients.** Part 1's server lane measures 8.
- **WebSocket over HTTP/2 or `wss://`.** The fallback isn't part of part 1.

## Options left out

| | Why not |
|---|---|
| Plain UDP, natively | Fastest by about 1 ms, and one crate. But the server would speak two protocols, and we would write reliability, encryption and congestion control. Kept as an option for native peer-to-peer. |
| WebRTC for client and server | Same latency as WebTransport for datagrams. But a connection needs an offer, an answer and ICE over a second channel. SCTP's reliable modes waited up to 1.3 s after a loss. Kept for part 2, where browsers must talk to browsers. |
| WebSocket only | TCP holds every message behind a loss: 26% of messages late, a p99 of 309 ms. |
| webrtc-rs | Its newest release, 0.22, is an alpha, and it brings its own async runtime. str0m does no I/O itself, so the server's loop drives it. |
| quinn alone, natively | A browser can't speak plain QUIC, so the server would still need HTTP/3 for WebTransport. wtransport is quinn with that layer. |

## What would change it

- **The owner refuses BSD-2-Clause.** Then the server speaks WebRTC to browsers and plain UDP to native clients, until wtransport drops octets.
- **Safari can't reach wtransport.** Then WebSocket becomes part of part 1 for Safari, or WebRTC replaces WebTransport in the browser.
- **The datagrams of a snapshot delta grow past one packet**, about 1,200 bytes. Then deltas go on streams, one per snapshot, and a newer snapshot cancels the older stream.
- **Part 2 finds a way to connect two browsers without WebRTC.** None exists in 2026.
