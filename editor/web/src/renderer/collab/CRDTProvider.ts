// CRDT Collaboration Provider — skeleton for real-time collaboration using Yjs
// This module provides a foundation for collaborative editing where multiple
// users can work on the same scene simultaneously.

// NOTE: These are type definitions only. The actual Yjs library would be
// imported at runtime when the editor is fully built.

export interface CollabUser {
    id: string;
    name: string;
    color: string;
    cursor?: { entityId: string; position: [number, number, number] };
}

export interface CollabAwareness {
    localUser: CollabUser;
    remoteUsers: Map<number, CollabUser>;
}

export type ChangeOrigin = 'local' | 'remote';

export interface CollabChangeEvent {
    origin: ChangeOrigin;
    entityIds: string[];
    timestamp: number;
}

/**
 * CRDTProvider manages a shared document that synchronizes scene state
 * between multiple connected editors.
 *
 * Architecture:
 * - Uses Yjs Y.Doc as the shared document
 * - Scene entities are stored in a Y.Map<EntityState>
 * - Transform updates use Y.Map for each component
 * - Awareness protocol tracks user cursors and selections
 * - WebSocket provider syncs with the collaboration server
 */
export class CRDTProvider {
    private roomName: string;
    private serverUrl: string;
    private connected = false;
    private listeners: Array<(event: CollabChangeEvent) => void> = [];
    private awareness: CollabAwareness;

    constructor(roomName: string, serverUrl: string, localUser: CollabUser) {
        this.roomName = roomName;
        this.serverUrl = serverUrl;
        this.awareness = {
            localUser,
            remoteUsers: new Map(),
        };
    }

    /**
     * Connect to the collaboration server.
     * In a full implementation, this would:
     * 1. Create a Y.Doc instance
     * 2. Set up a WebsocketProvider pointing to serverUrl
     * 3. Initialize awareness protocol
     * 4. Sync initial state
     */
    connect(): void {
        // Placeholder: In production, connect Y-WebSocket provider
        this.connected = true;
    }

    disconnect(): void {
        this.connected = false;
        this.listeners = [];
    }

    /**
     * Apply a local change to the shared document.
     * In production: uses Y.Doc.transact() to batch changes.
     */
    applyLocalChange(entityId: string, data: Record<string, unknown>): void {
        if (!this.connected) return;

        const event: CollabChangeEvent = {
            origin: 'local',
            entityIds: [entityId],
            timestamp: Date.now(),
        };
        this.notifyListeners(event);
    }

    /**
     * Subscribe to changes (both local and remote).
     */
    onChange(listener: (event: CollabChangeEvent) => void): void {
        this.listeners.push(listener);
    }

    /**
     * Update local user's awareness state (cursor position, selection).
     */
    updateAwareness(cursor: CollabUser['cursor']): void {
        this.awareness.localUser.cursor = cursor;
    }

    getRemoteUsers(): CollabUser[] {
        return Array.from(this.awareness.remoteUsers.values());
    }

    get isConnected(): boolean {
        return this.connected;
    }

    get room(): string {
        return this.roomName;
    }

    private notifyListeners(event: CollabChangeEvent): void {
        for (const listener of this.listeners) {
            listener(event);
        }
    }
}
