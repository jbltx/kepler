---
default: minor
---

# A player session can drive a character

Three new requests let a session with the role `player` play a character in a running game: `drive` takes the character, `sense` says what it perceives, and `act` sends a decision. The game's input journal records each decision with its tick, so a replay needs no session. The protocol is now version 10.
