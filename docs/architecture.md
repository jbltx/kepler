# Kepler Engine Architecture

This document describes the high-level architecture of the Kepler engine, covering executables, module boundaries, data flow, and key design decisions.

---

## Design Philosophy

Kepler follows three core principles:

1. **AI-First** — Every subsystem exposes tools through the MCP server, enabling AI assistants to query, create, and modify game objects via JSON-RPC 2.0.
2. **Collaborative** — Asset locking, version tracking, and CRDT-based scene editing allow multiple developers to work simultaneously.
3. **Modular** — Each engine module is a separate CMake library with explicit public dependencies, allowing independent compilation, testing, and reuse across the editor, player, and daemon binaries.

---

## Executables

The repo produces three binaries that share the engine modules:

| Binary | Purpose | UI | Engine | MCP |
|--------|---------|----|----|----|
| `kepler-editor` | Authoring environment | CEF (web panels) over a native SDL3 + Vulkan window | in-process | in-process via `window.kepler.call` |
| `kepler-player` | Shipped runtime | None — game UI is the game | in-process | none |
| `kepler-daemon` | Headless engine for AI/CI/remote | None | per-session, in-process | over WebSocket (JSON-RPC 2.0) |

```
┌───────────────────────────────────────────────────────────┐
│ kepler-editor (C++ exe)                                   │
│   ┌─────────────────────────────────────────────────────┐ │
│   │ SDL3 window + Vulkan viewport region                │ │
│   └─────────────────────────────────────────────────────┘ │
│   ┌─────────────────────────────────────────────────────┐ │
│   │ CEF subwindows hosting editor/web (React app)       │ │
│   │ window.kepler.call(method, params) → MCPHost        │ │
│   └─────────────────────────────────────────────────────┘ │
│   in-process: Engine, ECS World, AssetManager, MCPServer  │
└───────────────────────────────────────────────────────────┘

┌───────────────────────────────────────────────────────────┐
│ kepler-player (C++ exe)                                   │
│   SDL3 window + Vulkan + engine — no MCP, no CEF.         │
│   The shipping target: loads cooked assets, runs the game.│
└───────────────────────────────────────────────────────────┘

┌───────────────────────────────────────────────────────────┐
│ kepler-daemon (C++ exe)                                   │
│   Headless engine + WebSocket on ws://127.0.0.1:9090.     │
│   Each editor/agent connection gets its own EditorSession │
│   with an isolated MCP server. Used by:                   │
│     - AI agents (Claude → MCP)                            │
│     - CI / automated tests                                │
│     - Future: remote/cloud collab                         │
└───────────────────────────────────────────────────────────┘
```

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
- `core` depends on nothing (only GLM, header-only)
- `ecs` depends on `core` + Flecs
- `render`, `scripting`, `net`, `mcp` depend on `core` only
- `ugas` depends on `core` + `ecs` + yaml-cpp
- `assets` depends on `core` + yaml-cpp
- `editor/shell` depends on core/ecs/render/assets/mcp/ugas/scripting + SDL3 (+ optional CEF)
- `player` depends on core/ecs/render/assets/ugas/scripting + SDL3
- `daemon` depends on core/ecs/render/assets/mcp + ixwebsocket

---

## Editor data flow

```
React UI (editor/web, hosted in CEF)
    │
    │  await window.kepler.call("scene.spawn", { ... })
    │
    ▼
CEF JS extension  → CefMessageRouter (browser-side)
    │
    ▼
MCPHost::process(json)        ← thread-safe wrapper
    │
    ▼
mcp::MCPServer::process_message(json)
    │
    ▼
CommandRouter dispatches to tool handlers
    ├── scene.{query,spawn,modify_transform,destroy}
    ├── asset.{create,import,list}
    ├── ugas.{create_attribute_set,define_effect,construct_ability}
    ├── collab.{lock_request,lock_release,vcs_commit}
    ├── sim.{start,inject_input,assert_state}
    └── vs.{create_graph,add_node,connect}
```

Dev workflow: when running `pnpm dev` against `kepler-daemon`, the bridge automatically falls back to WebSocket — `WebSocketBridge.ts` detects the absence of `window.kepler` and connects to `ws://127.0.0.1:9090`.

---

## Render pipeline

```
Scene Graph
    │  update_transforms() — recursive world matrix propagation
    ▼
Render Graph  (DAG of passes)
    │  add_pass() → compile() → topological sort
    ▼
Execution order
    │  bind resources → execute draw/dispatch
    ▼
RHI backend  (NullRHI today; VulkanRHI is the next milestone)
```

---

## Threading model

Currently single-threaded by design. The next pass:

- **Main thread** — game logic, ECS tick, UGAS, CEF message-loop pumping
- **Render thread** — render graph execution, GPU submission
- **Asset thread** — async asset loading + content hashing
- **Network thread** — daemon's WebSocket I/O

The CEF JS bridge runs on CEF's UI thread; `MCPHost` serializes calls so the engine thread doesn't have to be aware of the bridge.

---

## Platform support

| Platform | Editor | Player | Daemon |
|----------|--------|--------|--------|
| macOS | ✅ SDL3 + Vulkan stub; CEF bundling pending | ✅ | ✅ |
| Windows | ✅ | ✅ | ✅ |
| Linux | ✅ | ✅ | ✅ |
