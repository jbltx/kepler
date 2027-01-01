---
default: major
---

# A world owns the names of its parts

`World::add_part` takes a `String` as well as a `&'static str`, and the world drops the name with itself. A program that names parts at run time, such as from a project file, no longer leaks a name per world. `World::part_hashes` now returns `String` keys, and so does `Differences::parts` in `kepler-replay`.
