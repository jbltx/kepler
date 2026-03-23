// Chat Panel component — AI assistant conversation interface
import React, { useState, CSSProperties } from 'react';
import { WebSocketBridge } from '../bridge/WebSocketBridge';
import { ChatSession } from '../models/ChatSession';

interface ChatPanelProps {
    bridge: WebSocketBridge;
    style?: CSSProperties;
}

export const ChatPanel: React.FC<ChatPanelProps> = ({ bridge, style }) => {
    const [session] = useState(() => new ChatSession('default'));
    const [input, setInput] = useState('');
    const [messages, setMessages] = useState(session.messages);

    const sendMessage = async () => {
        if (!input.trim()) return;

        const userMsg = session.addMessage('user', input.trim());
        setInput('');
        setMessages([...session.messages]);

        // In the future, this would route through the MCP server
        // For now, just echo back a placeholder response
        try {
            const result = await bridge.call('sim.assert_state', { message: userMsg.content });
            session.addMessage('assistant', `Engine response: ${JSON.stringify(result)}`);
        } catch {
            session.addMessage('system', 'Engine not connected. Messages will be sent when connection is restored.');
        }
        setMessages([...session.messages]);
    };

    return (
        <div style={{ ...style, display: 'flex', flexDirection: 'column', background: '#181825', color: '#cdd6f4' }}>
            <h3 style={{ margin: 0, padding: '8px', fontSize: '13px', textTransform: 'uppercase', color: '#a6adc8', borderBottom: '1px solid #313244' }}>
                AI Assistant
            </h3>
            <div style={{ flex: 1, overflowY: 'auto', padding: '8px' }}>
                {messages.map(msg => (
                    <div key={msg.id} style={{ marginBottom: '8px', fontSize: '13px' }}>
                        <strong style={{ color: msg.role === 'user' ? '#89b4fa' : '#a6e3a1' }}>
                            {msg.role === 'user' ? 'You' : 'Kepler'}:
                        </strong>{' '}
                        {msg.content}
                    </div>
                ))}
            </div>
            <div style={{ display: 'flex', padding: '8px', gap: '4px', borderTop: '1px solid #313244' }}>
                <input
                    type="text"
                    value={input}
                    onChange={(e) => setInput(e.target.value)}
                    onKeyDown={(e) => e.key === 'Enter' && sendMessage()}
                    placeholder="Ask the AI assistant..."
                    style={{ flex: 1, padding: '6px 8px', background: '#1e1e2e', border: '1px solid #313244', borderRadius: '4px', color: '#cdd6f4' }}
                />
                <button onClick={sendMessage} style={{ cursor: 'pointer' }}>Send</button>
            </div>
        </div>
    );
};
