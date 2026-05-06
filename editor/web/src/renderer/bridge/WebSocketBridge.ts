// WebSocket bridge to C++ MCP engine daemon
import type { JsonRpcRequest, JsonRpcResponse } from '../../shared/types';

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

    public onConnectionChange?: (connected: boolean) => void;
    public onNotification?: (method: string, params: unknown) => void;
    public onReconnected?: () => void;

    constructor(url: string) {
        this.url = url;
    }

    connect(): void {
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

                    // Notifications: messages without an id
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
    }

    async call(method: string, params?: Record<string, unknown>): Promise<unknown> {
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

            // Timeout after 30 seconds
            setTimeout(() => {
                if (this.pending.has(id)) {
                    this.pending.delete(id);
                    reject(new Error(`RPC timeout: ${method}`));
                }
            }, 30000);
        });
    }

    get isConnected(): boolean {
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
