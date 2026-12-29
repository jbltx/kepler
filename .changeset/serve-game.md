---
default: minor
---

# `kepler serve-game` runs a game server, and the player joins one

`kepler serve-game [<folder>]` runs arena for players on other programs and devices, over WebTransport. It listens on 127.0.0.1, or on the local network with `--lan`, and prints the SHA-256 of the certificate that it makes at each start. `--port`, `--tick-rate`, `--players`, `--ticks` and `--out` change how it runs, and Ctrl+C stops it. The first player that joins drives the hero.

`kepler-player --join <url> --cert-hash <hash>` joins such a server, and so does the web player's page with `?join=<url>&hash=<hash>`.
