---
default: major
---

# The web page plays any project

`node apps/player/web/run.mjs serve <project>` builds the page, cooks the project and serves both. The blocks' code runs in the browser's own WebAssembly, and the state hashes are the native ones.

- `?live` plays in the run of `kepler play <project> --hub`, and `?join=…&hash=…` in that of `kepler serve-game <project>`, with the role that the project gives. The page shows the keys of that role.
- `run.mjs check` and `run.mjs bench` need the project: `check <project> <script>`, `bench <project>`.
- The page holds no game any more: 2.6 MB gzipped, from 10.5 MB. `?figures`, `?key=` and dropping a replay on the page are gone with it.
