# Kepler Engine Documentation

Welcome to the **Kepler Engine** documentation — an AI-first collaborative 3D game engine.

## Quick Links

- [**Architecture**](architecture.md) — System design, module dependencies, three executables (editor/player/daemon)
- [**Engine Modules**](modules.md) — Complete API reference for the C++ engine modules
- [**Building**](building.md) — Build instructions, CEF/SDL3 dependencies, platform notes
- [**Editor**](editor.md) — Native C++ shell + CEF + React UI architecture, JS↔C++ bridge
- [**Projects**](projects.md) — `kepler.yaml` schema, scene format, the cook tool, bootstrap a new project

## Getting Started

```bash
# Clone and build
git clone https://github.com/jbltx/kepler.git
cd kepler
cmake -B build -DCMAKE_BUILD_TYPE=Release -DKEPLER_BUILD_TESTS=ON
cmake --build build --config Release -j$(nproc)

# Run all 215 tests
ctest --test-dir build -C Release --output-on-failure
```

## Engine Modules

| Module | Library | Description |
|--------|---------|-------------|
| [Core](modules.md#core) | `kepler::core` | Types, UUID, math, logging, memory, platform |
| [ECS](modules.md#ecs) | `kepler::ecs` | Flecs v4 wrapper with built-in components |
| [Render](modules.md#render) | `kepler::render` | RHI, DX12 stub, render/scene graph, shaders |
| [Assets](modules.md#assets) | `kepler::assets` | Asset manager, YAML, hashing, locks, VCS |
| [UGAS](modules.md#ugas) | `kepler::ugas` | Gameplay abilities, attributes, effects |
| [Scripting](modules.md#scripting) | `kepler::scripting` | Visual scripting, node graph, compiler, VM |
| [MCP](modules.md#mcp) | `kepler::mcp` | JSON-RPC 2.0 server, 19 engine tools |
| [Net](modules.md#net) | `kepler::net` | Messages, snapshots, replication, prediction |

## Source Code

The full source is available at [github.com/jbltx/kepler](https://github.com/jbltx/kepler).
