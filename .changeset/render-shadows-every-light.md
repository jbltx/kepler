---
default: minor
---

# Every kind of light casts shadows, from one atlas with a budget per frame

A `Light` with `shadows: true` casts them: cascades for a parallel light, a cube for a bulb, one view for a spot up to `shadow::WIDEST_SPOT`, a cube for a wider one. The sun's single map becomes four stable cascades.

- `Light` has two new fields: `shadows` and `cookie`. Write `shadows: false, cookie: None` for the light as before.
- `View::shadows` now reaches that far beyond the target, from the eye on, as cascades do.
- All views share an atlas of 2048 × 2048 pages. `Renderer::set_shadow_budget` takes a `ShadowBudget`: the most views a frame draws (40) and the pages (2). The sun comes first, then parallel lights, then the lamps that look largest.
- `shadow::Plan::new` tells, without a graphics card, which lights cast and their tiles.
- `Renderer::set_cookies` takes up to 8 pictures that spots shine through, picked with `Light::cookie`.
- A sun below the horizon casts no shadows.
- The `lighting` sample has a switch for the shadows of each kind of light, and spots that shine through a window.
