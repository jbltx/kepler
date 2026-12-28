---
default: minor
---

# Arena has a real hero, goblins and sounds

Natively and on the web page, arena now draws a textured hero and goblins with their own clips: walk, cast or claw, hit and down. The goblins stand at 0.6 of the hero's height. Fireball hits, claws, lava, the start of a cast and the end of a round play real sounds. Unity AI made the files, and the `.unityai.json` beside each one says how.

- `Model::add_clip` takes a clip from another file with the same bones, and `Model::hold_in_place` keeps a bone from walking away.
- `CLIPS` also knows `claw` for casting and `down` for down.
- `kepler-player --model` still draws another model, and `?figures` on the web page draws the test model.
