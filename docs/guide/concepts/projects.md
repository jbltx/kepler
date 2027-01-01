---
title: Projects
order: 5
section: concepts
---

# Projects

A game is a project: a folder that the engine loads, with no Rust of its own. Its `project.toml` names everything else, in general terms only. The engine knows no genre, so a project says what its game is.

`kepler-project` reads and checks a project. `load` gives a `Project` whose names all resolve, or every problem at once, each with its file and its field.

## The folder

```text
my-game/
  project.toml        what the project is, see below
  entities/           UGAS documents and scenes
  input/              InputAction, InputActionSet, InputMapping and InputModifier documents
  blocks/motion/      a block: block.toml, its documents and its code
  ui/                 screens
  sounds.toml         the sound table
  states.toml         the animation states
```

Only `project.toml` has a fixed place. The other paths are what the file says.

## `project.toml`

```toml
name = "example"
documents = ["entities"]          # folders of UGAS documents and scenes
input = ["input"]                 # folders of input documents
tick = ["motion/Move", "motion/Stop"]

[[blocks]]
name = "motion"
path = "blocks/motion"            # holds a block.toml
code = "blocks/motion/motion.wasm"
systems = ["Move", "Stop"]

[presentation]
screens = ["ui/hud.toml"]
render = "render/post.toml"
presets = "render/presets.toml"
sounds = "sounds.toml"
states = "states.toml"
models = ["models"]               # files or folders
textures = ["textures"]           # files or folders

[[roles]]
name = "pilot"
seats = 1
sets = ["Moving"]
controls = ["mover-1"]

[[roles]]
name = "helper"
takers = ["agent"]
actions = ["Push"]
controls = ["Mover"]

[[roles]]
name = "watcher"
```

Only `name` is needed. A list or a table that isn't there is empty. A field that the format doesn't have is an error, so a typo never goes unseen.

### Paths

Every path is relative to the project, with `/` in between, and without `.`, `..` or a symbolic link on the way. It must be there: a file where the format wants a file, a folder where it wants a folder. A pipe or a socket is neither. `project.toml` itself can't be a symbolic link.

### Documents

`documents` and `input` are folders. `kepler-content` reads each one as `check_folder` does, and loads all their documents together, so a role or a scene can name a document of any folder. A problem names the file in the project, such as `input/actions.yaml`, and the place in the document. An input folder takes only input documents.

### Blocks and the tick

Each block has a unique `name`, a folder with a `block.toml`, and the systems that its code holds. The `block.toml` must be one that `kepler-blocks` reads, and declare the same `name`. A block with systems needs its `code`. The loader checks that the file is there; `kepler-script` reads it when the game runs.

`tick` is the order in which the systems run in each tick, as `<block>/<system>`. Each system of each block is there exactly once.

The engine has three steps of its own: `ugas` (effects, abilities and the clock), `physics` (the bodies move) and `regions` (who entered a region gets its effects, who left loses them). `tick` may name each once, to put it between the systems. The steps it doesn't name run first, in that order. So by default a tick runs UGAS, the physics, the regions, then the systems.

### Bodies

A body is the rigid body of a placement. The runtime builds one for each entry of `bodies`, and a region for each region of each scene.

```toml
[[bodies]]
placement = "mover-1"
shape = "capsule"
length = 1.0
radius = 0.4
motion = "dynamic"
velocity = [0, 0, 2]
```

| Field | Means |
|---|---|
| `placement` | The `instanceId` of a placement with a position, in one scene. One body each |
| `shape` | `sphere` with `radius`, `box` with `half` (half its size on X, Y and Z), or `capsule` along Y with `length` (of its straight part) and `radius`. In metres |
| `motion` | `dynamic` falls and is pushed. `static` never moves, such as a floor |
| `velocity` | Metres per second at the start. Only for a dynamic body |

A region holds whoever's position is inside: that of its placement, or the centre of its body after each physics step. The size doesn't count. The engine refuses a body that it can't simulate, such as one too small or too fast, when the game starts.

### Roles

A role says who may send which actions, and which entities they control. Nothing about roles is built in: the server's `Rules` and the player's join read them.

| Field | Means |
|---|---|
| `name` | Unique. Letters, digits, `-` and `_` |
| `seats` | How many may hold it at once, in the order they join. Leave it out for any number |
| `takers` | `person`, `agent` or both. Both if left out |
| `sets` | `InputActionSet` names: their actions may be sent |
| `actions` | `InputAction` names that may be sent too |
| `controls` | Placement instances of a scene, or controllers for every entity that has one |

The order of the file is the order of the roles: a join gives a newcomer the first one that still has a seat and takes them. Someone with no role watches. A role with no actions only watches too, such as `watcher` above.

## Problems

Each problem is one line: the file, the field, and what is wrong.

```text
project.toml: roles[0].sets[0]: no InputActionSet is named Flying
project.toml: tick: motion/Stop is missing: each system must have its place
entities/mover.yaml: document 3 /placements/0/controller: ...
```

`crates/author/project/tests/fixtures/example` is a small neutral project to start from.
