---
default: patch
---

# A full server's refusal reaches the player before the server closes

`serve-game` keeps a refused player's connection until the refusal is sent and acknowledged, also with `--lag`. `kepler_wire::socket::Connection` gets `finish_ordered` and `ordered_sent` for that, and `is_closed` turns true only once what arrived on the ordered stream before the close is queued.
