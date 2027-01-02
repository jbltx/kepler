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
  blocks/.origin/     each block as it came, for `kepler block update`
  ui/                 screens
  sounds.toml         the sound table
  states.toml         the animation states
  models/             the models
  figures.toml        the figure map: what draws which entities
  cameras.toml        the camera rigs
  playtests/          the playtests, see below
```

Only `project.toml` and `playtests/` have a fixed place. The other paths are what the file says.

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
figures = "figures.toml"          # the figure map, see below
cameras = "cameras.toml"          # the camera rigs, see below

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

Each block has a unique `name`, a folder with a `block.toml`, and the systems that its code holds. `kepler block add` writes the entry, see [Blocks](blocks.md). The `block.toml` must be one that `kepler-blocks` reads, and declare the same `name`. A block with systems needs its `code`. The loader checks that the file is there; `kepler-script` reads it when the game runs.

`code` is a wasm module, or the `Cargo.toml` of the block's script crate. `kepler play` and `kepler serve-game` cook such a crate with `kepler-cook` each time they read the project, in a folder of the user's cache, one per project: `$XDG_CACHE_HOME/kepler/cooked`, else `~/.cache/kepler/cooked`, or `%LOCALAPPDATA%\kepler\cooked` on Windows. `KEPLER_CACHE` names another cache folder. The engine owns that folder, never the project, as cook empties part of it. Cargo rebuilds only what changed, so a second cook is quick, and what runs is always the crate as it is now. So a project keeps no built wasm in git.

### The sandbox and the native build

A block's code runs in one of two ways, with the same state hashes for the same inputs:

- **In the wasm sandbox**, while you edit: `kepler play`, `kepler serve-game` and `kepler-player <project folder>` cook each script crate to wasm, as above. A change to a crate shows at the next run, and a block's code can't reach the machine.
- **Natively**, to ship: `kepler build <project folder> [--target <target>] [--out <folder>]` makes the package of the project for a platform. It writes a crate that links the engine's player and each block's script crate through `kepler-sdk`, and compiles it for release. The crate only lists the project's blocks, so the engine still holds no game. The package holds the program and the files of the project that the player reads, the same that a web build takes: not the sources of the blocks' code, hidden files or files that the project doesn't name. It runs on a machine without Rust or the project's folder, and cooks nothing. Its player plays its data, or another project folder given on its command line. Its server, `<name>-server`, serves its data to players on other machines, as `kepler serve-game` does, with the same options but no project folder, and with the same checks of what players send. Both run the blocks' systems as native code, and give the sandbox's state hashes.

```sh
kepler build games/playground                  # build/playground/linux/ on Linux
build/playground/linux/playground-server --lan # prints its address and certificate hash
build/playground/linux/playground --join https://<address>:4433 --cert-hash <hash>
```

`--target` picks a row of one table, by default the system that runs `kepler build`. A native target builds only on its own system, as no toolchain is downloaded.

| Target | Package, in `<out>/<target>/` |
|---|---|
| `linux` | the player, the server and their data in `project/`, for a tarball |
| `windows` | the player's and the server's `.exe` and their data in `project/`, for a zip |
| `macos` | `<name>.app`, with its `Info.plist`, both programs in `Contents/MacOS` and the data in `Contents/Resources/project` |
| `web` | what the [web page](../index.md) reads, in `<out>` itself; `--web` says the same |
| `ios`, `android` | not yet: an Xcode project or `.ipa`, and an `.apk` or `.aab` with its Gradle project. They need their own toolchains |

A new platform adds a row to `apps/kepler/src/package.rs`: where its player, its server, its data and its own files go. `--no-compile` writes the crate and the package's data, and leaves cargo to you. `--out` is `build/<project name>` by default, or `build/<project name>-web` for the web. It must be a new or empty folder, or one that holds only an earlier build: `kepler build` lists the files it made in `kepler-build.txt`, with their hashes. A rebuild removes those files, and only while they are as it made them. Any other file, or a listed one that changed, stops the build with its path, and nothing is touched. Cargo's `target/` stays. Not done yet: icons, signing and store packages.

A native build needs each block's `code` to be its `Cargo.toml`: a wasm file has no Rust to link. Build again after a change to a crate or to the data.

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

### What a placement starts with

A block takes the setup of a unit from components, such as who drives it or which side it is on. Its `KB.md` says which ones the game writes. `starts` writes them, one entry for each placement:

```toml
[[starts]]
scene = "Field"
placement = "mover-1"
components = { motion_pace = [2.5], motion_home = [0, 0, 4] }
```

| Field | Means |
|---|---|
| `scene` | The name of a scene |
| `placement` | The `instanceId` of a placement of that scene. One entry each |
| `components` | The numbers of each component, always as a list, also for one number. `[]` is a component with no numbers |

The runtime writes them when it builds the world, before the first tick, so the first snapshot and the first state hash hold them. A placement without an entry starts with no component, and a block has no default for it.

A component must be one that a system of the project's blocks declares in its `READS` or `WRITES`. The engine refuses any other when the game starts, and names the placement. The blocks' documents hold what a unit's attributes are; a scene's `attributeOverrides` change those.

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
| `camera` | The name of the [camera](#camera-rigs) that a seat of the role looks through. The first camera if left out |

The order of the file is the order of the roles: a join gives a newcomer the first one that still has a seat and takes them. Someone with no role watches. A role with no actions only watches too, such as `watcher` above. In a project without roles there is no such rule: everybody plays and may send every action, alone, on a server, in a run that a host shares and peer to peer.

Peer to peer, with no server, each peer applies the same rule to the pads it gets: an action that the player's role may not send makes the pad count as empty, and so does any pad of a player without a role. The seats are state of the world, so every peer gives the same seats before the first tick, and a rollback keeps them. The player gives them in the order of the players' numbers, as a server does to people who join. [Netcode](../areas/netcode.md) says how to run a project that way.

Each player controls one entity at most: the [own entity](#screens) of their seat among those that their role `controls`. Where no role `controls` anything, it is the first placement with the player's `playerIndex`. One rule serves all: the player's input actions activate the abilities granted with them on that entity, their camera follows it, and a block's system reads it with `Tick::controlled`, each entity with its player, or `Tick::player_of` for one entity. Where several players have the same entity, the first of them controls it for a system. An entity that a system despawned is nobody's from then on, also for the systems later in that tick, and no other seat moves to another entity. It follows the seats when they change, also after a rollback or a restored save. When a seat change gives a player another entity, the actions they hold start again as presses on it.

## Playtests

A playtest is a JSON file in `playtests/`, or in a folder in it. `kepler play <project>` plays each one, in the order of their paths, and the hub plays them at each `submit`. Each starts from tick 0 with its own `seed`, 16 hex digits, or 7 with `kepler play` and 0 on the hub if it names none. So give each one a seed.

```json
{
  "seed": "0000000000000007",
  "steps": [
    { "set": { "MoveX": 1 } },
    { "advance": 1.0 },
    { "observe": "moved" },
    { "expect": "hero", "attributes": { "Health": 100 }, "tags": ["State.Moving"], "without": ["State.Dead"] }
  ]
}
```

- `set` gives input actions of a player their values, player 0 if it names none. A value holds until a later `set`, as a key stays down.
- `advance` runs that many seconds, 60 ticks a second.
- `observe` prints the tick and the state hash there.
- `expect` names an instance of a placement: the Current Value of each attribute, the tags it holds and those it doesn't. An instance, attribute or tag that the project lacks stops the playtest, so that a typo isn't a result.

Player 0 sits at the start. Any other player sits when a step first sets their actions, after the players below them. Each takes a role as a server gives one to a person who joins: the first that still has a seat and takes people, or none (see Roles).

`kepler play` prints each playtest with `passed` or `FAILED`, a line for each `observe`, and a line for each `expect` that didn't hold, with the file, the step, the tick and both values:

```text
playtests/walk.json: FAILED in 60 ticks
  @60 moved 3c1f0d9a2b7e4f55
  playtests/walk.json: step 4, tick 60: Health of hero is 80, expected 100
2 playtests, 1 failed
```

Its exit code is 0 if all passed, 1 if an expectation didn't hold, and 2 if a playtest can't run: then it says why and plays no more. `kepler play <project> --script <file>` plays one file the same way, and records its replay.

## The figure map

`presentation.figures` names a TOML file that says what draws each entity, so the engine draws no entity of its own. `kepler-project` loads and checks it, and gives it as `Project::figures`. The player draws the models: a body without a figure is drawn as its shape.

```toml
[[figure]]
controller = "Mover"              # or instance = "mover-1", or tag = "State.Moving"
model = "models/mover.gltf"       # a file among presentation.models
scale = 0.5                       # 1 if left out
offset = [0, -0.9, 0]             # from the middle of the body to the origin of the model
turns = "way"                     # body if left out

[[figure.extra]]                  # a clip from another file, for the same bones
clip = "push"                     # the name that the states know it by
model = "models/mover-push.glb"
in_place = true                   # false if left out
markers = "models/mover-push.glb.markers.json"

[figure.clips]                    # an animation state, and the names of its clip in this model
moving = ["Armature|Move", "move"]
```

| Field | Means |
|---|---|
| `instance`, `controller`, `tag` or `region` | What it draws, with exactly one of them: the placement of a scene with this instance name, every entity with this controller, every entity with this tag of a `TagRegistry`, or every region with this name (see below). Two figures never name the same one |
| `model` | A file that is there, in one of `presentation.models` |
| `scale` | More than 0 |
| `offset` | `[x, y, z]` in metres, from the middle of the body to the origin of the model, turned as the model is. A character has its origin between its feet, so half the height of its body down puts it on the ground. Without a body, it is from the placement, or from the origin of the region |
| `turns` | `body`: as the body is turned, so a ball rolls. `way`: upright, and along the way it goes over the floor, so a character walks ahead. A camera that turns with it takes the same turn |
| `markers` | A marker file for the first clip of `model`, among `presentation.models` too. Without one, the player finds the planted feet from the clip itself |
| `extra` | Clips from other files, see below |
| `clips` | For a state of `presentation.states`, the names of its clip, the first one that the model has first. A state that isn't here takes the clips of `states.toml` |

Tools often write each clip to a file of its own. Each `[[figure.extra]]` takes the first clip of such a file, whose bones have the names of those of `model`:

| Field | Means |
|---|---|
| `clip` | Its name, for `clips` of a state or of the figure. The model can't have a clip of this name already, and some state must play it |
| `model` | The file, as the figure's `model` |
| `in_place` | Keeps the bone `Hips` where the clip starts it over the floor, for a clip that steps away: the game says where a character is |
| `markers` | The marker file of this clip |

Several figures can match one entity, such as one for its instance and one for its controller. Only one draws it, the most precise: the figure of its instance, else of its controller, else the first figure of the file that names one of its tags. `figure_of` picks it.

### The look of a region

A region is an area with effects, and nothing draws it unless a figure names it:

```toml
[[figure]]
region = "Swamp"
model = "models/swamp.glb"
```

The model sits at the region's origin and is stretched over it: what the model has from -1 to 1 along each axis goes from one side of the region to the other. So one model fits a region of any size, and follows when the scene changes it. For a sphere, that is its radius along each axis; for a box, its `halfExtents`. A `scale` other than 1 makes it that much bigger or smaller than the region. For a flat pool, write a flat model: a disc of radius 1, slightly above 0 so that the floor doesn't hide it.

The colours, the pictures and the glow (`emissiveFactor`) are those of the glTF materials. The model plays the clip of the rest state of `states.toml`, if it has it.

### Marks

A `[[mark]]` shows something with an entity besides its figure, such as its name over it or a disc under it. The entries are in the same file as the figures, so a block can bring its own.

```toml
[[mark]]
controller = "Mover"              # or instance = "mover-1", or tag = "State.Moving"
screen = "ui/over-mover.json"     # a screen document over the entity
offset = [0, 1.5, 0]              # from the middle of the body

[[mark]]
tag = "State.Chosen"
model = "models/ring.glb"         # or a model, among presentation.models
scale = 0.6                       # 1 if left out
offset = [0, -0.85, 0]
```

| Field | Means |
|---|---|
| `instance`, `controller` or `tag` | What it goes with, with exactly one of them, as for a figure. A mark never takes the place of a figure or of another mark: each one that matches is shown. One with a `tag` comes and goes with the tag |
| `screen` | A [screen document](../areas/ui.md), drawn with its bottom middle at the point of the mark. In it, [`own/...`](#screens) is the entity that it is over, whoever watches. It keeps its size at any distance, and fades while something stands in front of it |
| `model` | A file as the figure's `model`, in the clip of the rest state. It can be flat. A bit above the floor, so that the floor doesn't hide it |
| `scale` | More than 0, only for a model |
| `offset` | `[x, y, z]` in metres, from the middle of the body, along the axes of the world. A mark stays upright, however the entity turns |

A screen that is over entities isn't one of `presentation.screens`: those are over the whole picture. An entity that nothing draws has no marks.

## Animation states

`presentation.states` names a TOML file that says what each model plays. The first state whose `when` holds wins, else the one that `rest` names.

```toml
rest = "still"

[[state]]
name = "down"
when = { tags = ["State.Down"] }
clips = ["fall"]                  # the first one that the model has
role = "on-origin"

[[state]]
name = "hurt"
when = { loses = "Energy", seconds = 0.5 }
clips = ["hit"]

[[state]]
name = "walk"
when = "moving"
clips = ["walk"]
loops = true                      # the others hold their last pose
role = "walk"

[[state]]
name = "run"
clips = ["run"]
loops = true
otherwise = "walk"                # for a model without a clip of its own for it
role = "run"

[[state]]
name = "still"
clips = ["idle"]
loops = true
```

| `when` | Holds |
|---|---|
| `"moving"` | while the entity moves faster than 0.1 m/s over the floor. It is the one sign that the player gives: it never holds for another word |
| `{ tags = [...] }` | while the entity has one of these tags, or one below it |
| `{ runs = "..." }` | while the entity does this ability |
| `{ loses = "...", seconds = ... }` | for so long after the entity lost some of this attribute |

The tags, the ability and the attribute must be in the documents. A state without a `when` plays through a role, `otherwise`, `after` or `rest`. `after = "down"` plays instead of the rest state right after `down`, until its clip ends.

The player plays a state with one of these roles in its own way:

| `role` | Means |
|---|---|
| `walk` | The clip goes as fast as the entity does, so that its planted feet don't slide. Without planted feet it plays as it is |
| `run` | Plays instead of `walk` from the speed at which both clips are as far from their own pace |
| `on-origin` | The hips of a clip from `extra` stay on the origin of the model, as a fall needs. The entity doesn't turn to its way in this state |

Planted feet are held where they touch the ground, in any state. Nothing of this is in the state of the game, so no model and no clip changes a state hash.

## Screens

`presentation.screens` names the [screens](../areas/ui.md), such as a HUD. They read values by name, and a name that the project lacks is a problem when the project loads.

| Name | Is |
|---|---|
| The name of a resource, such as `drift.offset` | The first number of this resource of a block's system |
| `own/instance` | The instance name of the person's own entity, which only a text can show |
| `own/<attribute>` | The Current Value of an attribute of the person's own entity |
| `own/<attribute>/max` | Its upper bound now, for an attribute with a `max` |
| `own/<ability>/cooldown` | How many seconds of the ability's cooldown are left. 0 without one |
| `own/<ability>/cooled` | How much of the cooldown is over, from 0 to 1. 1 without one |

`when` takes a flag:

| Flag | Holds while |
|---|---|
| `session.outcome` | The round has an outcome. `session.outcome.mine` if it is the person's |
| `own` | The person has an entity of their own |
| `own/<tag>` | It has this tag of a `TagRegistry`, or one below it |
| `own/<ability>/active` | The ability runs |
| `own/<ability>/cooling` | It doesn't run, and is on cooldown |
| `own/<ability>/blocked` | Neither, but a tag or another ability keeps it from starting |
| `own/<ability>/short` | None of these, but the entity can't pay its cost, at the level of any grant |
| `own/<ability>/ready` | None of these: it can start |

The own entity is the one of the person's seat. Seats are numbered over the roles in the order of the file: with a role of 1 seat first, the 2 seats of the next role are players 1 and 2. A player whose number is among the seats of their role has the entity that the role `controls` at that place, in the order of the scenes, so a seat keeps its entity when another player leaves. Another holder, such as one who chose the role, has the first entity that no such seat has, by their numbers, and the first one if none is left. A role without `seats` has the numbers from its first on, as a join gives it every newcomer then; a role after it has no numbered seats. Without a server, the person has the first seat of the first role. Exactly one of the five flags of an ability holds for an entity that has it. With several grants of it, one that runs makes it `active`, and one that the entity can pay for makes it `ready`.

Someone who watches, or whose role controls nothing, has no own entity: each `own` flag is off, and each `own` number shows as `-`. In a screen of a [mark](#marks), the own entity is the one that the mark goes with. Put `"when": "own"` on a box to hide it from who has none. An attribute or ability that the own entity lacks shows the same way.

```json
{ "when": "own", "children": [
  { "text": "Energy {own/Energy} of {own/Energy/max}" },
  { "bar": "own/Energy", "max": "own/Energy/max", "width": 240, "height": 10 },
  { "text": "Dash in {own/Dash/cooldown:1} s", "when": "own/Dash/cooling" }
] }
```

## Camera rigs

`presentation.cameras` names a TOML file of cameras. The engine has no camera mode: a view from behind, from above or from the eyes is a rig that a project writes. A control changes one value of the camera while an input action moves; whoever binds keys or sticks to the action does so in the input documents. Like the figure map, the loader checks the rigs. The player shows the camera that the role of the person's seat names, or the first camera. Who only watches sees the first camera.

```toml
[[camera]]
name = "along"
follow = "mover-1"                # leave out for a camera that stays where it is put
position = [0, 2, -6]             # from what it follows, turned as that is; else from the origin
rotation = [0, -10, 0]            # yaw, pitch and roll in degrees
turns = "heading"                 # all if left out; heading stays level; none keeps world axes
zoom = 1                          # 1 if left out; 2 shows things twice as big

[[camera.control]]
axis = "yaw"                      # x, y, z, yaw, pitch, roll or zoom
action = "Look"                   # an InputAction
rate = 90                         # how much the value changes in a second at full input
smoothing = 0.1                   # seconds to close most of the gap; 0 if left out, for at once

[[camera.control]]
axis = "zoom"
action = "Zoom"
rate = 0.5
min = 0.5                         # the value stays between min and max; each can be left out
max = 2
```

Each camera has a unique `name`. `follow` is a placement instance or a controller, as in a role's `controls`, or `"own"`: the [own entity](#screens) of the seat that looks through the camera. So two seats of one role each follow their own entity with one camera. A project whose placement instance or controller is named `own` can't have such a camera: rename it. For who watches, a camera that follows `"own"` follows what the first role controls. `turns` says how much of the turn of what it follows the camera's offset and facing take: `all` of it, only the `heading`, its turn about the up axis, so that the camera stays level behind a body that rolls, or `none`. Only a camera with `follow` can have `heading` or `none`. `x`, `y` and `z` move the `position`. A camera has at most one control for each axis, and its value at the start is between `min` and `max`. Every number is finite.

### A camera that frames several

Instead of following one entity, a camera can keep several in the picture, such as two that face each other or a whole team.

```toml
[[camera]]
name = "both"
frame = ["mover-1", "Mover"]      # placement instances and controllers; a controller counts each it drives
position = [0, 4, -10]            # the way from their middle to the camera; its length doesn't count
distance = [4, 30]                # the nearest and the farthest from their middle; [2, 50] if left out
margin = 1                        # how far around each one still shows; 1 if left out
```

The camera looks at the middle of those that are drawn now, the middle of the box around them, from the way of `position`. It moves back until each one, with `margin` around it, fits in the picture of the view, in its width and its height, so a wide window comes nearer to those that stand side by side. It also keeps each one, with its margin, beyond the near plane of the picture, so none is cut away when they stand in line with the view. It never goes nearer than the first `distance` or farther than the second, which wins. A yaw control orbits it about the middle, and `x`, `y` and `z` change the way. The camera fits them as at zoom 1, so `zoom` makes them bigger or smaller: above 1 it may crop them. It moves by time, not by frame, about two thirds of the way in 0.4 seconds, so one that leaves or comes back doesn't make it jump. While none is there, it stays where it is. Each view has its own camera: two people who look through one such camera each see it from their own window.

A camera has either `follow` or `frame`, not both. `distance` and `margin` need `frame`, and `position` can't be `[0, 0, 0]`. The nearest distance is more than 0 and not more than the farthest; the margin is 0 or more.

To take a picture of it, put such a camera first in a project's `cameras.toml`, then `cargo run --release -p kepler-player -- --frames 120 --screenshot after.png <project folder>`.

## A block's own tables

A block's folder can hold its own `sounds.toml`, `states.toml`, `figures.toml` and `cameras.toml`, in the same form as the project's. Each path in them is relative to the block's folder, so a block's figure draws a model of the block, and its sound plays a file of the block. A block's model needs no place in `presentation.models`.

The engine reads one table of each, so the loader joins each block's table with the project's own, in the order of `[[blocks]]`. `Project::sound_table` and `Project::state_table` hold the joined text, with each sound file relative to the project. `Project::figures`, `Project::marks` and `Project::cameras` hold the entries of all of them.

A name that two tables define is a problem that names both files, and neither wins: a sound for the same tag and effect, a state, a figure for the same instance, controller or tag, a camera, or a key at the top such as `rest`.

```text
blocks/motion/cameras.toml: camera[0].name: the camera along is also in cameras.toml: rename one of them
```

## Problems

Each problem is one line: the file, the field, and what is wrong.

```text
project.toml: roles[0].sets[0]: no InputActionSet is named Flying
project.toml: roles[0].camera: no camera is named behind: name one of presentation.cameras or of a block's cameras.toml, or leave it out for the first
project.toml: tick: motion/Stop is missing: each system must have its place
project.toml: starts[0].placement: no placement instance of Field is named mover-2
project.toml: starts[0].components.motion_pace[0]: must be a finite number, for mover-1 of Field
entities/mover.yaml: document 3 /placements/0/controller: ...
figures.toml: figure[0].clips.flying: no animation state is named flying
figures.toml: figure[0].extra[1].model: models/push.glb isn't there
states.toml: state[0].when.tags[0]: no tag is named State.Flying
cameras.toml: camera[0].control[0].action: no InputAction is named Peek
cameras.toml: camera[1].follow: "own" is the entity of the seat, but a placement instance or controller is named own too: rename it
cameras.toml: camera[2].frame[1]: no placement instance or controller is named mover-9: name one
```

What needs the blocks' code is checked when the game starts:

```text
project.toml: starts: scene Field, placement mover-1: no system of a block declares a component motion_pase
```

`crates/author/project/tests/fixtures/example` is a small neutral project to start from.
