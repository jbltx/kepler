---
default: minor
---

# Sounds play once when a tick runs again

In a run with peers, or ahead of a server, a correction no longer repeats the sounds of the ticks that run again. A sound of something that never happened fades out, and one that the guess missed starts late. `Audio::hear_as` names the sound of a cue, and `Audio::fade` fades it out. A loop plays as long as its entity shows the cue, also for who joined after its start or missed its end.
