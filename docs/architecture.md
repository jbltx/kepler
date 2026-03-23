# Kepler Engine Architecture

This document describes the high-level architecture of the Kepler engine, covering module boundaries, data flow, and key design decisions.

---

## Design Philosophy

Kepler follows three core principles:

1. **AI-First** — Every subsystem exposes tools through the MCP server, enabling AI assistants to query, create, and modify game objects via JSON-RPC 2.0.
2. **Collaborative** — Asset locking, version tracking, and CRDT-based scene editing allow multiple developers to work simultaneously.
3. **Modular** — Each engine module is a separate CMake library with explicit public dependencies, allowing independent compilation and testing.

---

## Module Dependency Graph

```
                    ┌──────────┐
                    │   core   │  ← Foundation: types, UUID, math, log, memory
                    └────┬─────┘
                         │
              ┌──────────┼──────────┬──────────┐
              │          │          │          │
         ┌────┴───┐ ┌────┴───┐ ┌───┴────┐ ┌───┴──────┐
         │  ecs   │ │ render │ │scripting│ │   net    │
         │ +flecs │ │        │ │         │ │          │
         └────┬───┘ └────────┘ └─────────┘ └──────────┘
              │
    ┌─────────┼──────────┐
    │         │          │
┌───┴────┐ ┌──┴───┐ ┌───┴──┐
│  ugas  │ │assets│ │ mcp  │
│+yaml-cpp│ │+yaml │ │      │
└────────┘ └──────┘ └──────┘
```

**Dependency rules:**
- `core` depends on nothing (only GLM, a header-only math library)
- `ecs` depends on `core` + Flecs
- `render`, `scripting`, `net`, `mcp` depend on `core` only
- `ugas` depends on `core` + `ecs` + yaml-cpp
- `assets` depends on `core` + yaml-cpp

---

## Data Flow

### Editor ↔ Engine Communication

```
Editor (Electron/React)
    │
    │  WebSocket (ws://127.0.0.1:9090)
    │  JSON-RPC 2.0 messages
    │
    ▼
MCP Server (C++)
    │
    │  CommandRouter dispatches to tool handlers
    │
    ▼
Engine Subsystems
    ├── scene.query / scene.spawn / scene.modify_transform
    ├── asset.create / asset.import / asset.list
    ├── ugas.create_attribute_set / ugas.define_effect
    ├── collab.lock_request / collab.lock_release
    ├── sim.start / sim.inject_input / sim.assert_state
    └── vs.create_graph / vs.add_node / vs.connect
```

### Render Pipeline

```
Scene Graph
    │
    │  update_transforms() — recursive world matrix propagation
    │
    ▼
Render Graph
    │
    │  add_pass() → compile() → topological sort
    │
    ▼
Execution Order
    │
    │  For each pass in order:
    │    Bind resources → Execute draw/dispatch
    │
    ▼
RHI Backend (NullRHI / DX12RHI / future Vulkan)
```

### Gameplay Loop (UGAS)

```
GameplaySystem::tick(dt)
    │
    ├── 1. Advance effect timers, remove expired
    ├── 2. Reset attributes to base values
    ├── 3. Re-apply all active effects (Add → Multiply → Override)
    └── 4. Tick ability cooldowns
```

### Multiplayer Networking

```
Server                              Client
  │                                   │
  │  Snapshot (full state)            │
  │ ─────────────────────────────────►│
  │                                   │  store snapshot
  │  SnapshotDelta (changed only)     │
  │ ─────────────────────────────────►│
  │                                   │  apply_delta()
  │                                   │
  │  ClientInput                      │
  │ ◄─────────────────────────────────│  record_input()
  │                                   │  store_prediction()
  │  InputAck                         │
  │ ─────────────────────────────────►│  confirm_state()
  │                                   │  (rollback if mismatch)
```

---

## Memory Model

### Linear Allocator

The engine provides a `LinearAllocator` for frame-scoped temporary allocations. Memory is allocated in a bump-pointer fashion and freed all at once via `reset()`.

```cpp
kepler::LinearAllocator frame_alloc(1024 * 1024); // 1 MB

void* vertex_data = frame_alloc.allocate(sizeof(Vertex) * count);
void* index_data  = frame_alloc.allocate(sizeof(u32) * index_count);

// ... use data for this frame ...

frame_alloc.reset(); // free everything at once
```

### UUID System

All entities, assets, and nodes are identified by 128-bit v4 UUIDs generated from a thread-local random engine. UUIDs are hashable (`std::hash<UUID>`) and can be used as `std::unordered_map` keys throughout the engine.

---

## Shader Cross-Compilation

The shader pipeline supports multiple source languages and target formats:

| Source | Target | Toolchain (planned) |
|--------|--------|---------------------|
| HLSL | SPIR-V (Vulkan) | DXC + SPIRV-Cross |
| HLSL | DXIL (DX12) | DXC |
| HLSL | MSL (Metal) | DXC + SPIRV-Cross |
| HLSL | WGSL (WebGPU) | Tint |
| GLSL | SPIR-V (Vulkan) | glslang |

The canonical source language is **HLSL**. All shaders are authored in HLSL and cross-compiled to platform-specific formats as needed.

---

## Serialization

### Asset Metadata (YAML)

```yaml
id: "550e8400-e29b-41d4-a716-446655440000"
name: "hero_mesh"
type: "Mesh"
source_path: "models/hero.fbx"
content_hash: "a1b2c3d4e5f67890"
```

### UGAS Definitions (YAML)

```yaml
# Ability definition
name: "Fireball"
trigger: "OnInput"
cooldown_duration: 3.0
effects:
  - name: "BurnDamage"
    duration_policy: "Duration"
    duration: 5.0
    modifiers:
      - attribute: "Health"
        op: "Add"
        value: -10.0
    tags:
      - "Fire"
      - "DoT"
```

---

## Threading Model

Currently single-threaded by design. Future threading strategy:
- **Main thread** — Game logic, ECS ticking, UGAS processing
- **Render thread** — Render graph execution, GPU submission
- **Asset thread** — Async asset loading and content hashing
- **Network thread** — Snapshot serialization, message I/O

---

## Platform Support

| Platform | Status | RHI Backend |
|----------|--------|-------------|
| Linux | ✅ Builds & tests pass | NullRHI |
| Windows | ✅ Supported | NullRHI, DX12 (stub) |
| macOS | ✅ Supported | NullRHI |
