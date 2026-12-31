---
default: minor
---

# Sounds play through an audio graph

`kepler-audio` has the blocks of an audio graph in `dsp`: gain in decibels, a constant-power pan, a
delay line, biquad filters (low-pass, high-pass, band-pass, low and high shelf), an envelope and a
limiter. A `Graph` mixes voices into buses, with sends between them, and starts each voice on its
sample, which `Graph::sample_of` gives for a tick of the game. The same graph gives the same bits
natively and as wasm. The sounds of arena play through it, and a loop that stops fades out over 10 ms
instead of clicking.
