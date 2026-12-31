---
default: minor
---

# A lobby joined by code

`kepler_relay::Lobby` lets a player create a match and share a short code such as `K7-PQ2`. Others join with it, each says whether it is ready, and the creator starts. Each player then gets the same seed, settings and peers, and a room of the relay to meet in. A wrong or expired code says so. Codes have no 0, O, 1 or I, and work for 10 minutes. Codes, seeds and rooms come from the operating system's randomness, so a player can't guess the next one.
