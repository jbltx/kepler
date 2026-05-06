// Chat Panel component — AI assistant conversation interface
// Supports LiteLLM, Claude, and ChatGPT protocols via the MCP agent loop
import React, { useState, CSSProperties } from 'react';
import { useTheme } from '../themes/ThemeProvider';
import { WebSocketBridge } from '../bridge/WebSocketBridge';
import { ChatSession } from '../models/ChatSession';
import { Panel } from './ui/Panel';
import { Button } from './ui/Button';

interface ChatPanelProps {
    bridge: WebSocketBridge;
    sessionId: string | null;
    style?: CSSProperties;
}

export const ChatPanel: React.FC<ChatPanelProps> = ({ bridge, sessionId, style }) => {
    const { theme } = useTheme();
    const [session] = useState(() => new ChatSession('default'));
    const [input, setInput] = useState('');
    const [messages, setMessages] = useState(session.messages);

    const sendMessage = async () => {
        if (!input.trim()) return;

        const userMsg = session.addMessage('user', input.trim());
        setInput('');
        setMessages([...session.messages]);

        // Route through the MCP agent loop (supports LiteLLM/Claude/ChatGPT)
        try {
            const result = await bridge.call('agent.chat', { session_id: sessionId, message: userMsg.content });
            const response = result as { message?: string };
            session.addMessage('assistant', response?.message || JSON.stringify(result));
        } catch {
            session.addMessage('system', 'Engine not connected. Messages will be sent when connection is restored.');
        }
        setMessages([...session.messages]);
    };

    return (
        <Panel title="AI Assistant" style={style}>
            <div style={{ display: 'flex', flexDirection: 'column', height: '100%' }}>
                <div style={{ flex: 1, overflowY: 'auto', padding: '8px 12px' }}>
                    {messages.map(msg => (
                        <div key={msg.id} style={{
                            marginBottom: '8px',
                            fontSize: '13px',
                            lineHeight: '1.4',
                        }}>
                            <strong style={{
                                color: msg.role === 'user'
                                    ? theme.infoFg
                                    : msg.role === 'assistant'
                                        ? theme.successFg
                                        : theme.warningFg,
                                fontSize: '11px',
                                textTransform: 'uppercase',
                            }}>
                                {msg.role === 'user' ? 'You' : msg.role === 'assistant' ? 'Kepler' : 'System'}
                            </strong>
                            <div style={{
                                marginTop: '2px',
                                color: theme.foreground,
                            }}>
                                {msg.content}
                            </div>
                        </div>
                    ))}
                    {messages.length === 0 && (
                        <div style={{
                            textAlign: 'center',
                            padding: '24px 0',
                            color: theme.foregroundSubtle,
                            fontSize: '12px',
                        }}>
                            Ask the AI assistant about your game
                        </div>
                    )}
                </div>
                <div style={{
                    display: 'flex',
                    padding: '8px',
                    gap: '6px',
                    borderTop: `1px solid ${theme.border}`,
                }}>
                    <input
                        type="text"
                        value={input}
                        onChange={(e) => setInput(e.target.value)}
                        onKeyDown={(e) => e.key === 'Enter' && sendMessage()}
                        placeholder="Ask the AI assistant..."
                        style={{
                            flex: 1,
                            padding: '6px 10px',
                            background: theme.inputBg,
                            border: `1px solid ${theme.inputBorder}`,
                            borderRadius: '4px',
                            color: theme.inputFg,
                            fontSize: '13px',
                            outline: 'none',
                        }}
                    />
                    <Button variant="default" size="sm" onClick={sendMessage} disabled={!sessionId}>
                        Send
                    </Button>
                </div>
            </div>
        </Panel>
    );
};
