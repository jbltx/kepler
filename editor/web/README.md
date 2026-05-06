# Kepler Web — editor UI

React + Vite SPA hosted inside the C++ `kepler-editor` shell via CEF.

## Architecture

The web app no longer runs in Electron. The `kepler-editor` C++ binary owns
the OS window (SDL3 + Vulkan), creates a CEF browser for the panels, and
serves these static files. See `editor/shell/` for the host code.

```
┌──────────────────────────────────────────────────┐
│  kepler-editor  (native C++ exe)                 │
│  ┌─────────────────────────────────────────────┐ │
│  │ SDL3 window + Vulkan viewport region        │ │
│  └─────────────────────────────────────────────┘ │
│  ┌─────────────────────────────────────────────┐ │
│  │ CEF subwindows hosting this React app       │ │
│  │ (kepler://app/index.html → editor/web/dist) │ │
│  └─────────────────────────────────────────────┘ │
│  Engine modules in-process (Phase 4: JS↔C++ bridge replaces WebSocket) │
└──────────────────────────────────────────────────┘
```

## Develop

```bash
cd editor/web
pnpm install
pnpm dev          # Vite dev server on http://localhost:5173/
pnpm build        # → editor/web/dist/  (loaded by CEF in production)
pnpm typecheck    # tsc --noEmit
```

When the shell launches, it points CEF at `editor/web/dist/` (or the dev
server URL when configured for local iteration).
