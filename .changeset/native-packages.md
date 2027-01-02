---
default: major
---

# `kepler build` makes a package for the platform

`--target` picks the package from one table: a folder with the program on Linux and Windows, an `.app` bundle on macOS, or the web's files. It defaults to the system that builds, and a native target builds only there. The package holds the program and only the files that the player reads, so it ships without the project's sources. The package has a server too, `<name>-server`, which serves the project as `kepler serve-game` does, with its blocks linked natively. iOS and Android have their rows, and say that they aren't made yet.

The generated crate calls `kepler_player::run_native(natives, data)`, where `data` is the folder of the project's data, relative to the program's folder.

`kepler` is a library too: `kepler::serve_native(natives, data, player)` runs the server of a build.
