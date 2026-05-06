# Kepler Editor

Native C++ shell that hosts a React/Vite UI inside CEF and runs the engine in-process.

---

## Architecture

```
┌──────────────────────────────────────────────────────────────┐
│  kepler-editor  (C++ exe — editor/shell/)                    │
│                                                              │
│  ┌────────────────────────────────────────────────────────┐  │
│  │ SDL3 window, Vulkan viewport region                    │  │
│  │   (engine renders the scene directly into this region) │  │
│  └────────────────────────────────────────────────────────┘  │
│                                                              │
│  ┌────────────────────────────────────────────────────────┐  │
│  │ CEF subwindows hosting editor/web/                     │  │
│  │   - Asset browser, property editor, chat panel         │  │
│  │   - kepler://app/index.html → editor/web/dist/         │  │
│  │   - window.kepler.call(method, params) → MCPHost       │  │
│  └────────────────────────────────────────────────────────┘  │
│                                                              │
│  In-process: Engine, ECS World, AssetManager, MCPServer      │
│              (no daemon, no WebSocket — direct calls)        │
└──────────────────────────────────────────────────────────────┘
```

---

## Repository layout

```
editor/
├── shell/                       # C++ shell — kepler-editor exe
│   ├── CMakeLists.txt
│   ├── cmake/find_cef.cmake     # Locates a Spotify CEF binary distribution
│   ├── include/kepler/editor/   # EditorApp, MCPHost, CEF wrappers
│   ├── src/
│   │   ├── main.cpp             # Entry; routes CEF helper subprocesses
│   │   ├── editor_app.cpp       # SDL + engine lifecycle
│   │   ├── mcp_host.cpp         # Thread-safe MCPServer wrapper
│   │   └── cef/                 # CEF integration (KEPLER_HAS_CEF gated)
│   │       ├── cef_lifecycle.cpp
│   │       ├── cef_app_impl.cpp
│   │       ├── cef_client_impl.cpp
│   │       ├── kepler_scheme.cpp        # kepler://app/ scheme handler
│   │       ├── js_bridge.cpp            # browser-side query handler
│   │       └── render_process_handler.cpp
│   └── resources/hello.html
│
└── web/                         # React app served by CEF
    ├── package.json
    ├── vite.config.ts           # base: './' → resolves under kepler:// or dev URL
    ├── tsconfig.json
    ├── index.html
    └── src/
        ├── renderer/            # All UI code (App, pages, components, themes)
        ├── shared/              # Cross-cutting types (JsonRpcRequest, etc.)
        └── ...
```

---

## JS↔C++ bridge

The editor shell injects `window.kepler.call` into every renderer-process V8 context. Calls round-trip through CEF's message router to `MCPHost::process`, which dispatches to the registered MCP tool handler and returns the JSON-RPC response.

```js
// React side (editor/web/...)
const { entity_id } = await window.kepler.call('scene.spawn', {
    name: 'Cube',
    position: [0, 5, 0],
});
```

```cpp
// Shell side (editor/shell/...)
mcp_host_.process(json_rpc_request) // → mcp::MCPServer::process_message → CommandRouter
```

`WebSocketBridge.ts` auto-detects `window.kepler`. When present it calls through it; when absent it falls back to `ws://127.0.0.1:9090` so `pnpm dev` against a separately-running `kepler-daemon` keeps working.

---

## CEF integration

CEF is **opt-in** at build time:

```bash
# Without CEF — the cef_* sources collapse to no-ops via KEPLER_HAS_CEF guards.
cmake -B build -DKEPLER_BUILD_EDITOR=ON

# With CEF — point at an unpacked Spotify CEF binary distribution.
cmake -B build \
    -DKEPLER_BUILD_EDITOR=ON \
    -DKEPLER_ENABLE_CEF=ON \
    -DKEPLER_CEF_DIR=/abs/path/to/cef_binary_131.3.5+...
```

Get a CEF distribution from <https://cef-builds.spotifycdn.com/index.html>. Pin a known-good version per platform; CEF 131+ targets Chromium 131+ and is the recommended baseline.

**macOS packaging** — CEF requires a `.app` bundle with 4 Helper variants in `Frameworks/`. `editor/shell/CMakeLists.txt` notes this as a follow-up; the C++ wrappers and JS bridge are wired and ready.

---

## Develop the React app

```bash
cd editor/web
pnpm install
pnpm dev          # vite on http://localhost:5173/
pnpm build        # editor/web/dist/  (auto-staged by CMake POST_BUILD)
pnpm typecheck    # tsc --noEmit
```

When the C++ shell builds, a `POST_BUILD` step runs `pnpm build` and copies `dist/` next to `kepler-editor` so CEF can serve it.

---

## Develop the C++ shell

```bash
cmake -B build -DCMAKE_BUILD_TYPE=Debug
cmake --build build --target kepler-editor

./build/editor/shell/kepler-editor                 # full window
./build/editor/shell/kepler-editor --headless --ticks 5
```

Headless mode is what the smoke tests use — no SDL window, but engine + ECS + MCP all initialize.

---

## Tests

| Suite | What it covers |
|-------|----------------|
| `EditorAppSmoke.*` | Init/shutdown, tick loop, double-init guard, RAII cleanup |
| `MCPHostTest.*`    | Round-trip through `MCPServer::process_message`, error envelope |

Run with `ctest -R EditorAppSmoke` / `ctest -R MCPHostTest`.
