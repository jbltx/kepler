---
default: minor
---

# The player runs any project peer to peer, with rollback

`kepler-player <project> --relay <url> --cert-hash <hash> --room <n> --players <n> --player <n>` plays a project with others through a relay, with no server of the game. All peers give the same seats, refuse one that runs another project or version, and say whom they wait for. `kepler_rollback::Session` tells whom it waits for and how far it is ahead, and gives out its journal as it goes, so that a long run keeps little memory.
