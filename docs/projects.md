# Kepler Projects

A Kepler project is a directory of source content (HLSL shaders, scene YAML,
assets) plus a `kepler.yaml` descriptor. The `kepler-cook` tool turns the
project into a runtime-ready bundle that `kepler-player` and `kepler-editor`
load via `--project <path>`.

## Layout

```
projects/<name>/
├── kepler.yaml              ← project descriptor
├── README.md                (optional)
├── content/                 ← source assets, git-versioned
│   ├── shaders/*.hlsl
│   ├── scenes/*.scene.yaml
│   └── meshes/  textures/  materials/  scripts/  (future)
├── code/                    ← optional native plugins (future)
└── .kepler/                 ← gitignored cache
    └── cooked/              ← kepler-cook output (binary SPIR-V, scenes)
```

The canonical example is `projects/triangle/`.

## `kepler.yaml`

```yaml
name: triangle
description: Hello triangle — first Kepler example project
kepler_version: "0.1.0"

startup:
  scene: content/scenes/main.scene.yaml

render:
  pipelines:
    triangle:
      vertex_shader:   { source: content/shaders/triangle.hlsl, entry: VSMain }
      fragment_shader: { source: content/shaders/triangle.hlsl, entry: PSMain }
```

| Field | Required | Notes |
|-------|----------|-------|
| `name` | yes | Identifier shown in logs and the player title bar |
| `description` | no | Free-form text |
| `kepler_version` | no | Engine version expected — semver string |
| `startup.scene` | no | Project-relative path to the scene loaded at boot |
| `render.pipelines.<name>` | no | Map of named graphics pipelines |
| `render.pipelines.<name>.vertex_shader.{source,entry}` | yes (per pipeline) | HLSL source path + entry function |
| `render.pipelines.<name>.fragment_shader.{source,entry}` | yes (per pipeline) | HLSL source path + entry function |

## Scene YAML

```yaml
entities:
  - name: TriangleMesh
    components:
      - transform: { position: [0, 0, 0] }
      - mesh: { pipeline: triangle, vertex_count: 3 }
```

| Component | Fields |
|-----------|--------|
| `transform` | `position: [x, y, z]`, `scale: [x, y, z]`, `rotation: [w, x, y, z]` (all optional) |
| `mesh` | `pipeline: <name>` (must match `render.pipelines` in `kepler.yaml`), `vertex_count: <u32>` |

Components are listed as a sequence of single-key maps so each entry self-
describes its component type. Unknown component types log a warning and are
ignored (forward-compat for future components).

## Cook step

The `kepler-cook` tool reads `kepler.yaml`, compiles HLSL → SPIR-V via glslang's
HLSL frontend, validates scene YAML by loading it, and writes everything into
`<project>/.kepler/cooked/`:

```
.kepler/cooked/
├── shaders/<pipeline>.vert.spv
├── shaders/<pipeline>.frag.spv
├── scenes/<scene>.scene.yaml
└── manifest.yaml          ← per-input { kind, input path, hash, output path }
```

Cook is hash-skipped: re-running with no source changes is a fast no-op.

### Invoking cook

**Automatic (default):** `kepler_add_project()` in CMake registers a
`cook_<name>` target that's a build dependency of `kepler-player` and
`kepler-editor` when `KEPLER_AUTOCOOK_PROJECTS=ON` (the default).

```bash
cmake --build build --target kepler-player    # cooks projects/triangle first
```

**Manual:**

```bash
cmake --build build --target cook_triangle    # cook only
build/tools/cook/kepler-cook --project projects/triangle [--force] [--output <dir>]
```

## Open + run

```bash
build/player/kepler-player --project projects/triangle
build/editor/shell/Debug/kepler-editor.app/Contents/MacOS/kepler-editor --project projects/triangle
```

Without `--project`, the editor still launches (CEF panel + empty viewport
clear color); the player runs an empty placeholder scene.

## Bootstrap a new project

1. Copy `projects/triangle/` to `projects/<your-name>/`.
2. Edit `name` in `kepler.yaml`.
3. Add `add_subdirectory(<your-name>)` to `projects/CMakeLists.txt`.
4. Add `kepler_add_project(${CMAKE_CURRENT_SOURCE_DIR})` in `projects/<your-name>/CMakeLists.txt`.
5. `cmake --build build --target kepler-player` will auto-cook + run.

## Architecture notes

- `kepler::project` (`engine/project/`) — loads `kepler.yaml` into `Project`.
- `kepler::scene` (`engine/scene/`) — loads `*.scene.yaml` into `SceneDef`,
  `instantiate(world, def)` materializes flecs entities + components.
- `kepler::cook` (`tools/cook/`) — `cook(CookOptions)` orchestrates the
  pipeline; `kepler-cook` is the CLI wrapper.
- `kepler::render::PipelineRegistry` — name → handle map populated at startup
  by player/editor after creating each project pipeline; consumed by
  `SceneRenderer` when binding pipelines for entities with `MeshComponent`.
- `kepler::render::SceneRenderer` — walks the ECS for entities with
  `MeshComponent`, looks up pipelines by name, issues `vkCmdBindPipeline +
  vkCmdDraw(vertex_count, ...)`.

## Roadmap

- Vertex/index buffer support so `MeshComponent` can reference real geometry
  (an asset UUID into `engine/assets/`).
- Project YAML grows raster-state fields per pipeline (cull, blend, depth).
- `kepler-cook` bundles cooked output into a single `.kep` archive for ship.
- `kepler::editor` HomePage gets a "recent projects" list + native open-folder
  picker so launches without `--project` aren't a dead end.
