# Kepler Editor

The Kepler Editor is an Electron-based, AI-first collaborative 3D game editor.

## Architecture

```
┌─────────────────────────────────────────────────┐
│                 Electron Shell                   │
│  ┌──────────┐  ┌──────────┐  ┌───────────────┐ │
│  │  Asset    │  │  3D      │  │  Chat Panel   │ │
│  │  Browser  │  │ Viewport │  │  (AI Assist)  │ │
│  └──────────┘  └──────────┘  └───────────────┘ │
│  ┌──────────────────────────────────────────┐   │
│  │         WebSocket Bridge (JSON-RPC)      │   │
│  └──────────────────┬───────────────────────┘   │
└─────────────────────┼───────────────────────────┘
                      │ ws://127.0.0.1:9090
┌─────────────────────┼───────────────────────────┐
│  C++ Engine Daemon   │                          │
│  ┌──────────────────┴───────────────────────┐   │
│  │         MCP Server (JSON-RPC 2.0)        │   │
│  └──────────────────────────────────────────┘   │
│  ┌────────┐ ┌─────┐ ┌──────┐ ┌─────┐ ┌─────┐  │
│  │  Core  │ │ ECS │ │Render│ │UGAS │ │ Net │  │
│  └────────┘ └─────┘ └──────┘ └─────┘ └─────┘  │
└─────────────────────────────────────────────────┘
```

## Setup (Future)

```bash
cd editor
npm install
npm run dev
```

## Components

- **AssetBrowser** — Browse and manage project assets
- **Viewport3D** — 3D scene rendering (WebGPU/Three.js)
- **ChatPanel** — AI assistant with context-aware tool calls
- **PropertyEditor** — Inspect and edit entity properties
- **WebSocketBridge** — JSON-RPC 2.0 client for MCP engine server
- **CRDTProvider** — Real-time collaboration using Yjs

## Collaboration

Uses Yjs CRDT for real-time multi-user editing:
- Scene state synchronized via Y.Doc
- User awareness (cursors, selections) via Awareness protocol
- Conflict-free concurrent editing

## Manual E2E Tests Required

The following tests need to be performed manually:
- [ ] Electron window launches correctly
- [ ] WebSocket bridge connects to C++ daemon
- [ ] Asset browser lists assets from engine
- [ ] Chat panel sends/receives messages
- [ ] Property editor displays entity data
- [ ] CRDT provider syncs between two editor instances
