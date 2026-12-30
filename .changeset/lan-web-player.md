---
default: minor
---

# A browser on another device can join a game server

`node apps/player/web/run.mjs --lan` serves the web player to the local network over HTTPS, with a self-signed certificate that the visitor accepts once: a browser gives WebTransport only to a secure page. `kepler serve-game` prints the page's address with `?join=…&hash=…` filled in, and with `--lan` the one for another device.
