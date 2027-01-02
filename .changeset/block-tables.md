---
default: minor
---

# A block brings its own sounds, animation states, figures and cameras

A block's folder can hold `sounds.toml`, `states.toml`, `figures.toml` and `cameras.toml`, with paths relative to that folder. A project joins each with its own table, in the order of its blocks: `Project::sound_table` and `Project::state_table` hold the joined text, with each sound file relative to the project, and `Project::figures` and `Project::cameras` have the block's entries too. A name that two tables define, such as a sound for the same cue, a state, a figure for the same entity or a camera, is a problem that names both files.
