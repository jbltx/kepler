# Kepler Editor

Documentation for the Kepler Editor — an Electron-based, AI-first collaborative 3D game editor.

---

## Overview

The Kepler Editor is the primary interface for creating games with the Kepler engine. It connects to the C++ engine daemon via WebSocket, providing a React-based UI for scene editing, asset management, and AI-assisted development.

```
┌─────────────────────────────────────────────────────┐
│                 Electron Shell                       │
│                                                     │
│  ┌──────────┐  ┌──────────────┐  ┌───────────────┐ │
│  │  Asset    │  │              │  │  Property     │ │
│  │  Browser  │  │  3D Viewport │  │  Editor       │ │
│  │           │  │              │  │               │ │
│  │           │  │              │  ├───────────────┤ │
│  │           │  │              │  │  AI Chat      │ │
│  │           │  │              │  │  Panel        │ │
│  └──────────┘  └──────────────┘  └───────────────┘ │
│                                                     │
│  ┌───────────────────────────────────────────────┐  │
│  │        WebSocket Bridge (JSON-RPC 2.0)        │  │
│  └─────────────────────┬─────────────────────────┘  │
│                        │                            │
│  ┌─────────────────────┴─────────────────────────┐  │
│  │        CRDT Provider (Yjs Collaboration)      │  │
│  └───────────────────────────────────────────────┘  │
└─────────────────────────────────────────────────────┘
```

---

## Technology Stack

| Layer | Technology | Purpose |
|-------|-----------|---------|
| Shell | Electron 30 | Desktop application container |
| UI | React 18 | Component-based user interface |
| Language | TypeScript 5.4 | Type-safe development |
| Collaboration | Yjs + y-websocket | CRDT-based real-time sync |
| Communication | WebSocket | JSON-RPC 2.0 bridge to engine |

---

## Project Structure

```
editor/
├── package.json            # Dependencies and scripts
├── tsconfig.json           # TypeScript configuration
├── README.md               # Editor-specific readme
└── src/
    ├── main/
    │   └── main.ts         # Electron main process
    ├── renderer/
    │   ├── App.tsx          # Root React component
    │   ├── index.tsx        # React DOM entry point
    │   ├── bridge/
    │   │   └── WebSocketBridge.ts   # JSON-RPC client
    │   ├── collab/
    │   │   └── CRDTProvider.ts      # Yjs collaboration
    │   ├── components/
    │   │   ├── AssetBrowser.tsx      # Asset management UI
    │   │   ├── ChatPanel.tsx         # AI assistant chat
    │   │   ├── PropertyEditor.tsx    # Entity property editor
    │   │   └── Viewport3D.tsx       # 3D viewport placeholder
    │   └── models/
    │       ├── AssetRef.ts          # Asset reference model
    │       └── ChatSession.ts       # Chat conversation model
    └── shared/
        └── types.ts         # Shared type definitions
```

---

## Components

### App (`App.tsx`)

The root component manages:
- WebSocket bridge lifecycle
- Connection status display
- Layout: sidebar (assets) | center (viewport) | right panel (properties + chat)

### AssetBrowser (`AssetBrowser.tsx`)

Browse project assets with type-based filtering. Communicates with the engine via `asset.list` RPC calls.

**Features:**
- List view of all registered assets
- Type labels (Mesh, Texture, Material, etc.)
- Selection state
- Refresh button

### Viewport3D (`Viewport3D.tsx`)

Placeholder for the 3D scene view. Will be implemented with WebGPU or Three.js.

**Planned features:**
- WebGPU canvas rendering
- Orbit/fly camera controls
- Entity selection via raycasting
- Transform gizmos (translate, rotate, scale)
- Grid overlay

### ChatPanel (`ChatPanel.tsx`)

AI assistant interface for natural-language interaction with the engine.

**Features:**
- Message history display
- Text input with Enter-to-send
- User/Assistant message styling
- Engine tool calls via MCP server

**Example interactions:**
```
User: Spawn a cube at position (0, 5, 0)
Assistant: [calls scene.spawn] Created entity "Cube" at (0, 5, 0)

User: What's the health of the player?
Assistant: [calls ugas.query] Player health: 85/100
```

### PropertyEditor (`PropertyEditor.tsx`)

Inspect and edit properties of the selected entity:
- Entity ID display
- Transform fields (X, Y, Z position)
- Component data (planned)

---

## WebSocket Bridge

The `WebSocketBridge` class manages the connection between the editor and the C++ engine daemon:

```typescript
const bridge = new WebSocketBridge('ws://127.0.0.1:9090');
bridge.connect();

// Call an engine tool
const result = await bridge.call('scene.query', { filter: 'all' });

// Connection events
bridge.onConnectionChange = (connected) => {
    console.log(connected ? 'Connected' : 'Disconnected');
};

bridge.disconnect();
```

**Features:**
- Auto-reconnect with 3-second backoff
- Promise-based RPC calls with 30-second timeout
- Pending request tracking
- Connection state management

### Protocol

The bridge communicates using [JSON-RPC 2.0](https://www.jsonrpc.org/specification):

**Request:**
```json
{
    "jsonrpc": "2.0",
    "method": "scene.spawn",
    "params": {
        "name": "Cube",
        "position": [0, 5, 0]
    },
    "id": 1
}
```

**Response:**
```json
{
    "jsonrpc": "2.0",
    "result": {
        "entity_id": "550e8400-e29b-41d4-a716-446655440000",
        "name": "Cube"
    },
    "id": 1
}
```

---

## Collaboration (CRDT)

The `CRDTProvider` manages real-time multi-user editing using Yjs:

```typescript
const provider = new CRDTProvider(
    'project-room-1',
    'ws://collab.example.com',
    { id: 'user-1', name: 'Alice', color: '#ff0000' }
);
provider.connect();
provider.applyLocalChange('entity-id', { position: [1, 2, 3] });
provider.onChange((event) => {
    console.log(`${event.origin} change to entities: ${event.entityIds}`);
});
```

**Architecture:**
- Each scene is a shared Yjs document (`Y.Doc`)
- Entity states are stored in `Y.Map<EntityState>`
- User awareness (cursors, selections) via the Awareness protocol
- Conflict-free merging of concurrent edits

---

## Models

### ChatSession

Manages conversation history:

```typescript
const session = new ChatSession('session-1');
session.addMessage('user', 'Create a terrain', [
    { type: 'asset', id: 'terrain-001', label: 'Heightmap' }
]);
session.lastMessage();
session.messageCount();
session.toJSON();
```

**Features:**
- Message roles: `user`, `assistant`, `system`
- Attachments: entity, asset, node, screenshot references
- Tool call recording

### AssetRef

Reference to an engine asset:

```typescript
const ref = new AssetRef({
    id: 'abc-123',
    name: 'hero_mesh',
    type: 'Mesh',
    sourcePath: 'models/hero.fbx',
    contentHash: 'a1b2c3d4e5f67890'
});
ref.displayName;  // "hero_mesh (Mesh)"
ref.extension;    // "fbx"
```

---

## Shared Types

The `types.ts` module defines interfaces shared between main and renderer processes:

```typescript
interface Vec3 { x: number; y: number; z: number; }
interface Transform { position: Vec3; rotation: Quat; scale: Vec3; }
interface EntityRef { id: string; name: string; transform: Transform; }
interface AssetMeta { id: string; name: string; type: AssetType; ... }
interface JsonRpcRequest { jsonrpc: '2.0'; method: string; params?: object; id: string | number; }
interface JsonRpcResponse { jsonrpc: '2.0'; result?: unknown; error?: { code: number; message: string }; id: ... }
interface ToolDescriptor { name: string; description: string; category: string; }
```

---

## Development

### Running in Development

```bash
cd editor
npm install
npm run dev    # Starts Electron with hot reload
```

### Type Checking

```bash
npm run build  # Runs tsc
```

### Linting

```bash
npm run lint   # Runs ESLint
```

---

## Manual E2E Tests

The following tests need to be performed manually as they require a running engine:

- [ ] Electron window launches correctly
- [ ] WebSocket bridge connects to C++ daemon on `ws://127.0.0.1:9090`
- [ ] Asset browser populates when engine is connected
- [ ] Chat panel sends messages and receives engine responses
- [ ] Property editor shows selected entity data
- [ ] CRDT provider syncs between two editor instances
- [ ] Reconnection works after engine daemon restart
