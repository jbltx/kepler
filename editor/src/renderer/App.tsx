// Kepler Editor — Root Application Component
import React, { useState, useEffect } from 'react';
import { AssetBrowser } from './components/AssetBrowser';
import { Viewport3D } from './components/Viewport3D';
import { ChatPanel } from './components/ChatPanel';
import { PropertyEditor } from './components/PropertyEditor';
import { WebSocketBridge } from './bridge/WebSocketBridge';

export const App: React.FC = () => {
    const [bridge] = useState(() => new WebSocketBridge('ws://127.0.0.1:9090'));
    const [connected, setConnected] = useState(false);
    const [selectedEntityId, setSelectedEntityId] = useState<string | null>(null);

    useEffect(() => {
        bridge.onConnectionChange = (isConnected) => setConnected(isConnected);
        bridge.connect();
        return () => bridge.disconnect();
    }, [bridge]);

    return (
        <div style={{ display: 'flex', flexDirection: 'column', height: '100vh' }}>
            <header style={{ padding: '8px 16px', background: '#1e1e2e', color: '#cdd6f4', borderBottom: '1px solid #313244' }}>
                <h1 style={{ margin: 0, fontSize: '16px' }}>
                    Kepler Editor {connected ? '🟢' : '🔴'}
                </h1>
            </header>
            <div style={{ display: 'flex', flex: 1, overflow: 'hidden' }}>
                <AssetBrowser bridge={bridge} style={{ width: '250px', borderRight: '1px solid #313244' }} />
                <Viewport3D style={{ flex: 1 }} onSelectEntity={setSelectedEntityId} />
                <div style={{ width: '300px', display: 'flex', flexDirection: 'column', borderLeft: '1px solid #313244' }}>
                    <PropertyEditor entityId={selectedEntityId} bridge={bridge} style={{ flex: 1 }} />
                    <ChatPanel bridge={bridge} style={{ flex: 1, borderTop: '1px solid #313244' }} />
                </div>
            </div>
        </div>
    );
};
