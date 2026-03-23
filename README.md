<p align="center">
  <img src="https://img.shields.io/badge/C%2B%2B-20-blue?logo=cplusplus" alt="C++20" />
  <img src="https://img.shields.io/badge/CMake-3.21+-064F8C?logo=cmake" alt="CMake" />
  <img src="https://img.shields.io/badge/TypeScript-5.4-3178C6?logo=typescript" alt="TypeScript" />
  <img src="https://img.shields.io/badge/License-Proprietary-red" alt="License" />
  <img src="https://img.shields.io/badge/Version-0.1.0-green" alt="Version" />
</p>

# Kepler Engine

**AI-first collaborative 3D game engine** built from the ground up for real-time multiplayer editing, visual scripting, and cross-platform rendering.

Kepler combines a modular C++20 engine core with an Electron-based editor, connected via a JSON-RPC 2.0 Model Context Protocol (MCP) server. Its architecture is designed for teams that want AI assistants integrated into every stage of the development workflow — from scene authoring to gameplay balancing.

---

## Features

- **Modular C++20 Engine** — Eight independent modules (core, ECS, render, assets, UGAS, scripting, MCP, net) with clean dependency boundaries
- **Flecs ECS** — High-performance Entity Component System using [Flecs v4](https://github.com/SanderMertens/flecs)
- **Render Hardware Interface** — Abstract RHI with pluggable backends (Null, DX12 stub); render graph with DAG-based pass scheduling
- **Cross-Platform Shader Pipeline** — Shader compiler skeleton supporting HLSL/GLSL → SPIR-V, DXIL, MSL, WGSL
- **Content-Addressable Asset Pipeline** — FNV-1a hashing, YAML metadata, lease-based locking, per-asset version history
- **UGAS (Unreal-style Gameplay Ability System)** — Attributes, effects with duration policies, abilities with cooldowns, YAML-driven definitions
- **Visual Scripting** — Node graph DAG with typed pins, cycle detection, bytecode compiler, register-based VM
- **MCP Server** — JSON-RPC 2.0 server with 19 engine tool stubs across scene, asset, UGAS, collaboration, and simulation domains
- **Multiplayer Networking** — Binary message serialization, snapshot/delta replication, priority-based update frequency, client-side prediction with server reconciliation
- **Electron Editor** — React-based UI with asset browser, 3D viewport placeholder, AI chat panel, property editor, WebSocket bridge, and CRDT collaboration skeleton (Yjs)
- **215 Unit Tests** — Comprehensive GoogleTest suite covering every engine module

---

## Architecture

```
┌─────────────────────────────────────────────────────────┐
│                    Electron Editor                       │
│  ┌────────────┐ ┌──────────┐ ┌──────────┐ ┌──────────┐ │
│  │Asset Browser│ │ Viewport │ │Chat Panel│ │Properties│ │
│  └────────────┘ └──────────┘ └──────────┘ └──────────┘ │
│  ┌────────────────────────────────────────────────────┐  │
│  │      WebSocket Bridge (JSON-RPC 2.0 Client)       │  │
│  └───────────────────────┬────────────────────────────┘  │
│  ┌────────────────────────────────────────────────────┐  │
│  │      CRDT Provider (Yjs — Real-time Collab)       │  │
│  └────────────────────────────────────────────────────┘  │
└──────────────────────────┼──────────────────────────────┘
                           │ ws://127.0.0.1:9090
┌──────────────────────────┼──────────────────────────────┐
│  C++ Engine Daemon       │                              │
│  ┌───────────────────────┴────────────────────────────┐ │
│  │         MCP Server (JSON-RPC 2.0)                  │ │
│  │         Command Router → 19 Engine Tools           │ │
│  └────────────────────────────────────────────────────┘ │
│                                                         │
│  ┌────────┐ ┌─────┐ ┌──────┐ ┌──────┐ ┌───────────┐   │
│  │  Core  │ │ ECS │ │Render│ │Assets│ │ Scripting │   │
│  │ types  │ │Flecs│ │ RHI  │ │ YAML │ │ Node+VM   │   │
│  │ math   │ │     │ │DX12  │ │ hash │ │           │   │
│  │ UUID   │ │     │ │graph │ │ lock │ │           │   │
│  │ log    │ │     │ │scene │ │ VCS  │ │           │   │
│  │ memory │ │     │ │shader│ │      │ │           │   │
│  └───┬────┘ └──┬──┘ └──┬───┘ └──┬───┘ └─────┬─────┘   │
│      │         │       │        │            │          │
│  ┌───┴─────────┴───────┴────────┴────────────┴───────┐  │
│  │                  UGAS                             │  │
│  │  Attributes · Effects · Abilities · GameplaySystem│  │
│  └───────────────────────────────────────────────────┘  │
│                                                         │
│  ┌────────────────────────────────────────────────────┐  │
│  │                Networking (net)                    │  │
│  │  Messages · Snapshots · Replication · Prediction  │  │
│  └────────────────────────────────────────────────────┘  │
└─────────────────────────────────────────────────────────┘
```

See [docs/architecture.md](docs/architecture.md) for a detailed walkthrough.

---

## Project Structure

```
kepler/
├── CMakeLists.txt              # Root build configuration
├── engine/
│   ├── core/                   # Types, UUID, math, logging, memory, platform
│   ├── ecs/                    # Flecs ECS wrapper, built-in components
│   ├── render/                 # RHI, DX12 stub, render graph, scene graph, shaders
│   ├── assets/                 # Asset manager, YAML serializer, content hash, locks, VCS
│   ├── ugas/                   # Gameplay abilities: attributes, effects, abilities, system
│   ├── scripting/              # Visual scripting: node graph, node types, compiler, VM
│   ├── mcp/                    # MCP server: JSON-RPC 2.0, command router, tool registry
│   └── net/                    # Networking: messages, snapshots, replication, prediction
├── editor/                     # Electron + React editor (TypeScript)
│   ├── src/main/               # Electron main process
│   ├── src/renderer/           # React components, WebSocket bridge, models
│   └── src/shared/             # Shared TypeScript types
├── tests/                      # GoogleTest unit tests (215 tests)
│   ├── core/                   # 4 test files
│   ├── ecs/                    # 1 test file
│   ├── render/                 # 4 test files
│   ├── assets/                 # 4 test files
│   ├── ugas/                   # 4 test files
│   ├── scripting/              # 3 test files
│   ├── mcp/                    # 3 test files
│   └── net/                    # 4 test files
└── docs/                       # Documentation (you are here)
```

---

## Getting Started

### Prerequisites

| Tool | Version | Notes |
|------|---------|-------|
| C++ compiler | C++20 support | GCC 12+, Clang 14+, MSVC 17.4+ |
| CMake | 3.21+ | Build system |
| Git | Any | For FetchContent dependencies |
| Node.js | 18+ | Editor only |
| npm | 9+ | Editor only |

### Building the Engine

```bash
# Clone
git clone https://github.com/jbltx/kepler.git
cd kepler

# Configure (downloads dependencies automatically via FetchContent)
cmake -B build -DCMAKE_BUILD_TYPE=Release -DKEPLER_BUILD_TESTS=ON

# Build
cmake --build build --config Release -j$(nproc)

# Run tests
ctest --test-dir build -C Release --output-on-failure
```

CMake will automatically fetch:
- [Flecs v4.0.4](https://github.com/SanderMertens/flecs) — Entity Component System
- [GLM 1.0.1](https://github.com/g-truc/glm) — Mathematics library
- [yaml-cpp 0.8.0](https://github.com/jbeder/yaml-cpp) — YAML serialization
- [GoogleTest v1.15.2](https://github.com/google/googletest) — Testing framework (when `KEPLER_BUILD_TESTS=ON`)

### Setting Up the Editor

```bash
cd editor
npm install
npm run dev
```

> **Note:** The editor is currently a scaffolding with placeholder components. The WebSocket bridge expects the C++ engine daemon to be running on `ws://127.0.0.1:9090`.

See [docs/building.md](docs/building.md) for detailed build instructions.

---

## Engine Modules

### Core (`engine/core`)

Foundation types, UUID v4 generation, GLM-based math (Vec3, Mat4, Quat, Transform), thread-safe logging, linear allocator, platform detection.

### ECS (`engine/ecs`)

Wraps Flecs v4 with Kepler's built-in components: `TransformComponent`, `NameComponent`, `SceneRoot`. Provides entity creation, destruction, and simulation ticking.

### Render (`engine/render`)

Abstract Render Hardware Interface with `NullRHI` (headless) and `DX12RHI` (stub) backends. Includes:
- **Render Graph** — DAG-based pass scheduling with topological sort and cycle detection
- **Scene Graph** — Spatial hierarchy with recursive world-matrix propagation
- **Shader Compiler** — Cross-compilation skeleton (HLSL/GLSL → SPIR-V, DXIL, MSL, WGSL)
- **Pipeline State** — Full graphics pipeline descriptor (rasterization, depth-stencil, blending)
- **GPU Resources** — Texture and buffer descriptors with usage flags

### Assets (`engine/assets`)

Content-addressable asset pipeline:
- **AssetManager** — UUID-keyed registry with type classification (Mesh, Texture, Material, etc.)
- **AssetSerializer** — YAML metadata read/write
- **ContentHash** — FNV-1a 64-bit hashing for change detection
- **LockManager** — Lease-based pessimistic locking for collaborative editing
- **VersionTracker** — Per-asset version history with commit messages

### UGAS (`engine/ugas`)

Unreal-style Gameplay Ability System:
- **Attributes** — Named stats (Health, Mana, etc.) with base/current/min/max values
- **Effects** — Modifiers (Add/Multiply/Override) with Instant/Duration/Infinite policies
- **Abilities** — Triggered actions with cooldowns, tag requirements, and effect payloads
- **GameplaySystem** — Tick-based processing: timers, expiration, attribute recalculation
- **UGASSerializer** — Full YAML round-trip for all gameplay definitions

### Scripting (`engine/scripting`)

Visual scripting architecture:
- **NodeGraph** — DAG with typed pins (Float, Int, Bool, String, Vec3, Any), cycle detection via DFS
- **NodeTypeRegistry** — 13 built-in types across Math, Logic, and Flow categories
- **Compiler** — Topological-order compilation to register-based bytecode
- **VM** — 256-register virtual machine with 15 opcodes

### MCP (`engine/mcp`)

Model Context Protocol server for AI integration:
- **JsonValue** — Recursive variant-based JSON type with full parser/serializer
- **JSON-RPC 2.0** — Request/response types with standard error codes
- **CommandRouter** — Method dispatch with tool registration and category filtering
- **MCPServer** — 19 built-in tool stubs: scene, asset, UGAS, collaboration, simulation, visual scripting

### Net (`engine/net`)

Multiplayer networking primitives:
- **NetMessage** — Binary serialization with PayloadWriter/PayloadReader (u8–u64, f32, string, UUID)
- **SnapshotManager** — Game state snapshots with configurable history, delta computation, delta application
- **ReplicationManager** — Entity replication with priority levels and frequency-based update scheduling
- **PredictionManager** — Client-side input prediction with server state confirmation and rollback support

See [docs/modules.md](docs/modules.md) for the complete API reference.

---

## Editor

The Kepler Editor is an Electron + React application providing:

| Component | Description |
|-----------|-------------|
| **AssetBrowser** | Browse and manage project assets with type filtering |
| **Viewport3D** | 3D scene rendering placeholder (WebGPU/Three.js planned) |
| **ChatPanel** | AI assistant with context-aware engine tool calls |
| **PropertyEditor** | Inspect and edit selected entity transforms |
| **WebSocketBridge** | JSON-RPC 2.0 client with auto-reconnect |
| **CRDTProvider** | Yjs-based real-time collaboration skeleton |

See [docs/editor.md](docs/editor.md) for details.

---

## Testing

All 215 tests run via GoogleTest:

```bash
# Run all tests
ctest --test-dir build -C Release --output-on-failure

# Run tests with verbose output
cd build && ./tests/kepler_tests --gtest_print_time=0

# Run specific test suite
cd build && ./tests/kepler_tests --gtest_filter="SnapshotManager.*"
```

Test coverage by module:

| Module | Tests | Areas Covered |
|--------|-------|---------------|
| Core | 4 files | UUID, memory allocator, math/transforms, engine lifecycle |
| ECS | 1 file | World creation, entity CRUD, simulation tick |
| Render | 4 files | Render graph, scene graph, DX12 RHI stub, shader compiler |
| Assets | 4 files | YAML serialization, content hashing, asset locks, version control |
| UGAS | 4 files | Attributes, abilities, gameplay system, YAML serialization |
| Scripting | 3 files | Node graph, node types registry, compiler + VM |
| MCP | 3 files | JSON-RPC parsing, command router, MCP server |
| Net | 4 files | Messages, snapshots, replication, prediction |

---

## CMake Options

| Option | Default | Description |
|--------|---------|-------------|
| `KEPLER_BUILD_TESTS` | `ON` | Build the unit test executable |
| `CMAKE_BUILD_TYPE` | — | `Debug`, `Release`, `RelWithDebInfo`, `MinSizeRel` |

---

## Dependencies

| Library | Version | License | Usage |
|---------|---------|---------|-------|
| [Flecs](https://github.com/SanderMertens/flecs) | 4.0.4 | MIT | Entity Component System |
| [GLM](https://github.com/g-truc/glm) | 1.0.1 | MIT | Mathematics (vectors, matrices, quaternions) |
| [yaml-cpp](https://github.com/jbeder/yaml-cpp) | 0.8.0 | MIT | YAML serialization |
| [GoogleTest](https://github.com/google/googletest) | 1.15.2 | BSD-3 | Unit testing framework |

Editor dependencies (npm):

| Package | Version | Usage |
|---------|---------|-------|
| React | 18.3+ | UI framework |
| Electron | 30+ | Desktop shell |
| Yjs | 13.6+ | CRDT collaboration |
| TypeScript | 5.4+ | Type-safe editor code |

---

## Documentation

Full documentation is available in the [`docs/`](docs/) directory:

- [**Architecture**](docs/architecture.md) — System design, module dependency graph, data flow
- [**Engine Modules**](docs/modules.md) — Detailed API reference for each C++ module
- [**Building**](docs/building.md) — Build instructions, platform notes, troubleshooting
- [**Editor**](docs/editor.md) — Editor architecture, components, WebSocket protocol

---

## Roadmap

- [ ] Vulkan RHI backend
- [ ] WebGPU viewport in editor
- [ ] AI agent loop with tool-use feedback
- [ ] Physics integration (Jolt)
- [ ] Audio engine (miniaudio)
- [ ] Live asset hot-reloading
- [ ] Networked play testing in-editor
- [ ] CI/CD pipeline with automated testing

---

## License

Proprietary — All rights reserved. See license terms for details.
