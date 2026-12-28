---
default: minor
---

# Changed keys stay after a restart

`kepler_input::Store` keeps the remaps of a player between two runs. Natively it is a file in the config folder of the user, such as `~/Library/Application Support/Kepler/arena/keys-0.json` on a Mac, `%APPDATA%` on Windows and `~/.config` elsewhere. In a browser it is `localStorage`. Each local player has its own, and none of it is in the save of a game.
