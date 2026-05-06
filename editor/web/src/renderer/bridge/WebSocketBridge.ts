// Bridge between the React UI and the engine.
//
// Two transports, auto-selected at runtime:
//   1. window.kepler.call(method, params)  — provided by the C++ editor shell
//                                              when the React app is hosted
//                                              inside CEF (production / Phase 4+)
//   2. WebSocket ws://127.0.0.1:9090       — fallback used by `pnpm dev` against
//                                              a separately-running kepler-daemon
//
// The class name "WebSocketBridge" is kept for stability with existing import
// sites; the in-process CEF transport is the preferred path.

import type { JsonRpcRequest, JsonRpcResponse } from '../../shared/types';

declare global {
    interface Window {
        kepler?: {
            call: (method: string, params?: Record<string, unknown>) => Promise<unknown>;
        };
    }
}

export class WebSocketBridge {
    private ws: WebSocket | null = null;
    private url: string;
    private nextId = 1;
    private pending = new Map<string | number, {
        resolve: (result: unknown) => void;
        reject: (error: Error) => void;
    }>();
    private reconnectTimer: ReturnType<typeof setTimeout> | null = null;
    private hasConnectedOnce = false;
    private inProcessReady = false;

    public onConnectionChange?: (connected: boolean) => void;
    public onNotification?: (method: string, params: unknown) => void;
    public onReconnected?: () => void;

    constructor(url: string) {
        this.url = url;
    }

    /**
     * In-process transport when the C++ shell exposes window.kepler.
     * The shell injects this in OnContextCreated / OnWebKitInitialized.
     */
    private get hasInProcessTransport(): boolean {
        return typeof window !== 'undefined' && !!window.kepler?.call;
    }

    connect(): void {
        if (this.hasInProcessTransport) {
            // The bridge is the editor shell — no socket needed.
            this.inProcessReady = true;
            this.hasConnectedOnce = true;
            // Defer to the next tick so listeners attached after construction
            // (e.g. onConnectionChange in EditorWorkspace useEffect) still fire.
            queueMicrotask(() => this.onConnectionChange?.(true));
            return;
        }

        try {
            this.ws = new WebSocket(this.url);

            this.ws.onopen = () => {
                if (this.hasConnectedOnce) {
                    this.onReconnected?.();
                }
                this.hasConnectedOnce = true;
                this.onConnectionChange?.(true);
                if (this.reconnectTimer) {
                    clearTimeout(this.reconnectTimer);
                    this.reconnectTimer = null;
                }
            };

            this.ws.onclose = () => {
                this.onConnectionChange?.(false);
                this.scheduleReconnect();
            };

            this.ws.onerror = () => {
                this.ws?.close();
            };

            this.ws.onmessage = (event) => {
                try {
                    const response: JsonRpcResponse = JSON.parse(event.data as string);
                    if (response.id !== undefined) {
                        const handler = this.pending.get(response.id);
                        if (handler) {
                            this.pending.delete(response.id);
                            if (response.error) {
                                handler.reject(new Error(response.error.message));
                            } else {
                                handler.resolve(response.result);
                            }
                        }
                    }
                    if (response.id === undefined && (response as any).method) {
                        this.onNotification?.((response as any).method, (response as any).params);
                    }
                } catch {
                    // ignore malformed messages
                }
            };
        } catch {
            this.scheduleReconnect();
        }
    }

    disconnect(): void {
        if (this.reconnectTimer) {
            clearTimeout(this.reconnectTimer);
            this.reconnectTimer = null;
        }
        this.ws?.close();
        this.ws = null;
        this.inProcessReady = false;
    }

    async call(method: string, params?: Record<string, unknown>): Promise<unknown> {
        // In-process: defer straight to the shell's MCPHost.
        if (this.hasInProcessTransport) {
            return window.kepler!.call(method, params);
        }

        if (!this.ws || this.ws.readyState !== WebSocket.OPEN) {
            throw new Error('WebSocket not connected');
        }

        const id = this.nextId++;
        const request: JsonRpcRequest = {
            jsonrpc: '2.0',
            method,
            params,
            id,
        };

        return new Promise((resolve, reject) => {
            this.pending.set(id, { resolve, reject });
            this.ws!.send(JSON.stringify(request));

            setTimeout(() => {
                if (this.pending.has(id)) {
                    this.pending.delete(id);
                    reject(new Error(`RPC timeout: ${method}`));
                }
            }, 30000);
        });
    }

    get isConnected(): boolean {
        if (this.hasInProcessTransport) return this.inProcessReady;
        return this.ws?.readyState === WebSocket.OPEN;
    }

    private scheduleReconnect(): void {
        if (!this.reconnectTimer) {
            this.reconnectTimer = setTimeout(() => {
                this.reconnectTimer = null;
                this.connect();
            }, 3000);
        }
    }
}
