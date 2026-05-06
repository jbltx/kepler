// Chat session model — manages conversation history with the AI assistant

export interface ChatAttachment {
    type: 'entity' | 'asset' | 'node' | 'screenshot';
    id: string;
    label: string;
}

export interface ChatMessage {
    id: string;
    role: 'user' | 'assistant' | 'system';
    content: string;
    timestamp: Date;
    attachments: ChatAttachment[];
    toolCalls?: ToolCallRecord[];
}

export interface ToolCallRecord {
    tool: string;
    params: Record<string, unknown>;
    result?: unknown;
    error?: string;
}

export class ChatSession {
    public readonly id: string;
    public messages: ChatMessage[] = [];

    constructor(id: string) {
        this.id = id;
    }

    addMessage(role: ChatMessage['role'], content: string, attachments: ChatAttachment[] = []): ChatMessage {
        const message: ChatMessage = {
            id: `msg_${Date.now()}_${Math.random().toString(36).slice(2, 8)}`,
            role,
            content,
            timestamp: new Date(),
            attachments,
        };
        this.messages.push(message);
        return message;
    }

    lastMessage(): ChatMessage | undefined {
        return this.messages[this.messages.length - 1];
    }

    messageCount(): number {
        return this.messages.length;
    }

    clear(): void {
        this.messages = [];
    }

    toJSON(): object {
        return {
            id: this.id,
            messages: this.messages.map(m => ({
                ...m,
                timestamp: m.timestamp.toISOString(),
            })),
        };
    }
}
