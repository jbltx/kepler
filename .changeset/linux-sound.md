---
default: minor
---

# Sound on Linux

`kepler-audio` plays through rodio on Linux too, and `Audio::open` opens the default device there. A Linux build needs the headers of ALSA, such as the package `libasound2-dev` on Ubuntu.
