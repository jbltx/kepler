---
default: minor
---

# Clients keep the hashes they restored, and `kepler replay check` compares them with the server's run

`kepler-player --join … --hashes <file>` writes the state hash of each tick that it restored from the server, when the window closes or on V. The web player downloads the same file on V. `kepler replay check <replay> --hashes <file>…` plays the server's replay and names the first tick where each client differs, or says that they all have the server's hashes.
