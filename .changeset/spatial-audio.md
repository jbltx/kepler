---
default: minor
---

# Sounds are heard from where their object is

A cue can name what it sounds from with `Cue::from`, and `Audio::place` tells where the listener
and each emitter are. A sound then falls off with the distance along a `space::Curve`, pans with
the constant-power law, and shifts its pitch with Doppler as the two move, also while it plays.
The graph's voices get a `pitch`, and `Graph::steer` glides a voice to a new gain and pan. In the
player the camera is the listener, and arena's characters are the emitters of their sounds.
