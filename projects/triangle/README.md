# Triangle — Kepler hello-world project

The canonical "first project" for Kepler. Renders a single colored triangle
inside `kepler-player` (and inside the editor's viewport region when launched
via `kepler-editor --project projects/triangle`).

## Layout

```
triangle/
├── kepler.yaml              ← project descriptor
├── content/
│   ├── shaders/triangle.hlsl
│   └── scenes/main.scene.yaml
└── .kepler/
    └── cooked/              ← gitignored; populated by kepler-cook
```

## Build + run

```bash
# from repo root, with the editor/player already configured
cmake --build build --target kepler-player
build/tools/cook/kepler-cook --project projects/triangle
build/player/kepler-player --project projects/triangle
```

When `KEPLER_AUTOCOOK_PROJECTS=ON` (the default) the cook step is wired as
a build dependency — `cmake --build build --target kepler-player` will
re-cook automatically when shaders or scenes change. Hash-skipped on no-op
re-runs so iteration stays fast.

## Bootstrap a new project

Copy this directory, edit `name` in `kepler.yaml`, and you're off.
