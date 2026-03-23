// Shared types between main and renderer processes

export interface Vec3 {
    x: number;
    y: number;
    z: number;
}

export interface Transform {
    position: Vec3;
    rotation: { x: number; y: number; z: number; w: number };
    scale: Vec3;
}

export interface EntityRef {
    id: string;  // UUID
    name: string;
    transform: Transform;
}

export interface AssetMeta {
    id: string;
    name: string;
    type: AssetType;
    sourcePath: string;
    contentHash: string;
}

export type AssetType =
    | 'Unknown' | 'Mesh' | 'Texture' | 'Material'
    | 'Scene' | 'Prefab' | 'Script' | 'Audio'
    | 'Animation' | 'Shader';

export interface JsonRpcRequest {
    jsonrpc: '2.0';
    method: string;
    params?: Record<string, unknown>;
    id: string | number;
}

export interface JsonRpcResponse {
    jsonrpc: '2.0';
    result?: unknown;
    error?: { code: number; message: string };
    id: string | number;
}

export interface ToolDescriptor {
    name: string;
    description: string;
    category: string;
}

// AI Agent types for LiteLLM/Claude/ChatGPT integration
export type AIProvider = 'litellm' | 'claude' | 'chatgpt';

export interface AgentConfig {
    provider: AIProvider;
    model: string;
    apiEndpoint?: string;
    systemPrompt?: string;
    maxIterations?: number;
    temperature?: number;
}

export interface AgentToolCall {
    id: string;
    name: string;
    arguments: Record<string, unknown>;
}

export interface AgentResponse {
    message: string;
    toolCalls?: AgentToolCall[];
    isFinal: boolean;
}

// Daemon session & viewport types
export interface ViewportBounds {
    x: number;
    y: number;
    width: number;
    height: number;
}

export interface SessionInfo {
    session_id: string;
    project_path: string;
}

export interface SessionOpenResult {
    session_id: string;
    project_path: string;
}

// Native API exposed by the preload script
export interface KeplerNativeAPI {
    getNativeWindowHandle: () => Promise<Buffer | null>;
}

declare global {
    interface Window {
        keplerNative?: KeplerNativeAPI;
    }
}

// Project types for the home page
export interface ProjectConfig {
    name: string;
    path: string;
    engineVersion: string;
    createdAt: string;
    lastOpened: string;
}
