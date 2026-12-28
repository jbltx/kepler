---
default: minor
---

# Change a key of arena, and it stays changed

`kepler-player --key Fire:Mouse.LeftButton:Key.F` casts the fireball with F from then on, also after a restart. Add `:swap` and the action that had F gets the left button. `--reset-keys` gives back the keys of the documents. On the web page it is `?key=Fire:Mouse.LeftButton:Key.F` and `?key=reset`, and the browser keeps them.

- `kepler-arena`: `Keys::rebind` takes the keys of a player. A binding that changes lets go first, and a key that is down when a binding gets it waits until it goes up. `Setup::input_mapping` gives the mapping document.
