---
default: minor
---

# `kepler build <project> --web` writes a project for the web player

It writes the files that the project names, its blocks cooked to wasm, and their list `project.json`. `kepler play <project> --hub` serves the same files to its page. Neither gives a page any other file of the folder. A project that names a hidden file, one behind a symbolic link or one outside its folder is refused.
