---
default: minor
---

# Play arena in the window and in a browser

`cargo run --release -p kepler-player` opens arena, and so does the web page of `node apps/player/web/run.mjs`. Walk with W, A, S and D, and cast the fireball with the left mouse button. Bars show Health, Mana and the cooldown. Flames show who burns, and who is at 0 Health lies on the floor. Nothing else happens at 0 Health yet.

- `--script <file>` presses the keys of a playtest without a window, together with `--frames` and `--screenshot`.
- The physics pile is now behind an option: `--bodies 300`, or `?bodies=300` on the page.
- Other keys: P pauses instead of Space, and Enter starts again instead of R. The documents of arena use Space and R.
- `kepler-render`: `Renderer::draw_with_signs` also draws signs, such as bars. They have their own color, without light or shadows.
- `kepler-arena`: `Arena::happened` tells casts and hits. `Actor` also has the Mana, and whether it casts, burns or waits for a cooldown. `Keys::release` lets go of all keys. `ScriptClock` turns the seconds of a playtest into ticks.
