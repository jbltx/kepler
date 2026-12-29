# Particle effects

`kepler-vfx` (`crates/present/vfx`) runs particle effects from documents. It is built for agents:
an agent can't watch a viewport, so an effect says in numbers what it should do, and a seeded run
without a screen checks those numbers. The design borrows the modifiers and expressions of
bevy_hanabi and the public material on VFX Graph and Niagara. It isn't a port of any of them.

Presentation only: particles never touch game state.

## The document

An effect is a TOML file. See `samples/render/effects/sparks.toml` for a whole one.

```toml
name = "sparks"
about = "a cone of orange sparks rising about 1.4 m"   # what it should look like, in words
seed = 7              # the same seed gives the same particles
capacity = 4096       # the most that live at once, at most 1048576

[spawn]
rate = 900            # a second, for `duration` seconds
duration = 0.6
bursts = [{ at = 0.0, count = 150 }]

[init]                # where and how each particle starts
position = { shape = "sphere", at = [0, 0.1, 0], radius = 0.05 }
velocity = { shape = "cone", axis = [0, 1, 0], angle = 22, speed = "random(3.5, 6)" }
life = "random(0.5, 1.0)"   # seconds
size = "random(0.03, 0.06)" # metres across
color = "#ffd8a0"           # sRGB, as a picture editor gives it, with alpha as `#rrggbbaa`

[[update]]            # in order, each step of 1/60 s
modifier = "gravity"

[render]
kind = "billboard"
size = "size * (1.2 - ratio)"
color = [[0.0, "#ffffff"], [0.4, "#ffa040"], [1.0, "#ff300000"]]   # times `init.color`
blend = "additive"    # or "alpha", which sorts back to front

[view]                # the camera of the measured run
eye = [0, 1.2, 5]
target = [0, 0.8, 0]

[targets]
duration = [1.2, 1.8]
height = [1.0, 2.0]
```

A field that the reader doesn't know is an error, so a typing error can't pass unseen.

### Modifiers

| Group | Name | Fields |
|---|---|---|
| spawn | rate, bursts | `rate`, `duration`, `bursts = [{ at, count }]` |
| init | position | `shape`: `point`, `sphere` (`radius`, `surface`), `box` (`half`); `at` |
| init | velocity | `shape`: `cone` (`axis`, `angle` in degrees, `speed`), `sphere` (`speed`), `vector` (`value`, three expressions) |
| init | life, size, color | an expression each, and a colour |
| update | `gravity` | `value`, by default `[0, -9.81, 0]` |
| update | `drag` | `amount`: the part of its speed a particle loses each second |
| update | `attractor` | `at`, `strength`: an acceleration towards `at` |
| update | `accelerate` | `value`: three expressions, such as wind that changes with `time` |
| update | `floor` | `height`, `bounce`: the part of the speed it keeps when it hits |
| render | `billboard` | `size`, `color` (one colour or keys over the life), `blend`, `sort` |

### Expressions

A number field can also be an expression in quotes. Each gives one number. There are numbers,
`+ - * /`, brackets, and:

- `age`, `life`, `ratio` (`age / life`, from 0 to 1), `time` (since the effect started), `size`
  (from `init.size`) and `speed`. Where a particle starts, only `time` is known.
- `random(low, high)`, only in `init`. Each call draws numbers of its own from the seed.
- `abs`, `sqrt`, `sin`, `cos`, `floor`, `fract`, `min`, `max`, `pow`, `clamp(x, low, high)`,
  `mix(a, b, t)`, `smoothstep(edge0, edge1, x)`.
- `curve(t, k0, k1, ...)`: through the keys at equal steps of `t` from 0 to 1.

There are no loops and no other names, so an expression always ends. The same expression runs on
the CPU and becomes WGSL for the graphics card.

## Targets

`[targets]` says what the effect should do. Each is optional.

| Target | Value | Measures |
|---|---|---|
| `duration` | `[low, high]` | Seconds until the last particle dies |
| `peak_alive` | `[low, high]` | The most particles alive at once |
| `height` | `[low, high]` | The most a particle rises above `init.position.at`, in metres |
| `spread` | `[low, high]` | The farthest a particle goes from it across, in metres |
| `coverage` | `[low, high]` | The largest part of the picture of `[view]` that particles cover |
| `color_from`, `color_to` | `{ color, within }` | The mean colour of the first and the last fifth of the time, in sRGB, at most `within` off in each channel |
| `direction` | `{ way, within }` | The mean way particles move, at most `within` degrees off |

`kepler_vfx::measure` runs the effect from its seed on the CPU, with the steps that the shaders
take, and gives a `Report`. `kepler_vfx::check` lists each target that the report misses with a
field to change:

```text
`targets.spread`: measured 1.5675393, wanted from 0.3 to 1.2. Fix: narrow the `angle` of `init.velocity`, or the shape of `init.position`
```

`Report::summary` says the run in one line, to compare with `about`:

```text
661 particles, orange, rising 1.4 m, 3.1 m across, gone by 1.6 s
```

An error in the document names its field and a fix the same way. So does an expression that gives
a number that isn't finite, such as `sqrt(0 - 1)`.

## On the graphics card

`Particles` holds an effect on the graphics card. Each step is a compute dispatch that ages, moves
and frees particles, then one that starts the new ones from a list of free places. The random
numbers come from a hash of the seed, the particle's number and the call, the same as on the CPU,
so a test compares the two. Effects step at a fixed 60 Hz, so a frame rate doesn't change them.
With `blend = "alpha"`, a bitonic sort puts them back to front before the billboards draw.

The sample `particles` in `samples/render` draws `sparks.toml`, and its test checks the targets.

## Later

These wait, see [#513](https://github.com/jbltx/kepler/issues/513):

- Ribbons and trails, mesh particles, lit particles.
- Particles inside the renderer: in its HDR picture before the post stages, so that bloom spreads
  them, tested against the depth buffer, soft near surfaces, and colliding with it.
- A `noise` modifier, and raw WGSL as an escape for blocks.
- Measures from the render on the graphics card: brightness over time, overdraw, GPU time, and a
  contact sheet of frames.
- Presets as blocks (fire, smoke, sparks, magic) that effects reference and override.
- Budgets per quality preset that refuse an effect over its GPU time or count.
- Effects that UGAS gameplay cues start.
- The budget of a million particles within a native frame, and a set count on the web, measured.
