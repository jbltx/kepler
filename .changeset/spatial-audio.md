---
default: minor
---

# Sounds are heard from where their source is

A cue can name the source it sounds from with `Cue::from`, and `Audio::place` tells where the
listener and each source are. A sound then falls off with the distance along a `space::Curve`,
pans with the constant-power law, and shifts its pitch with Doppler as the two move, also while it
plays. The graph's voices get a `pitch`, and `Graph::steer` glides a voice to a new gain and pan.
