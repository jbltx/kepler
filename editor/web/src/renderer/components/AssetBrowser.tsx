// Asset Browser component — displays and manages project assets
import React, { useState, useEffect, CSSProperties } from 'react';
import { useTheme } from '../themes/ThemeProvider';
import { WebSocketBridge } from '../bridge/WebSocketBridge';
import { Panel } from './ui/Panel';
import { Button } from './ui/Button';

interface AssetBrowserProps {
    bridge: WebSocketBridge;
    sessionId: string | null;
    style?: CSSProperties;
}

interface AssetItem {
    id: string;
    name: string;
    type: string;
}

export const AssetBrowser: React.FC<AssetBrowserProps> = ({ bridge, sessionId, style }) => {
    const { theme } = useTheme();
    const [assets, setAssets] = useState<AssetItem[]>([]);
    const [selectedId, setSelectedId] = useState<string | null>(null);

    const refreshAssets = async () => {
        try {
            const result = await bridge.call('asset.list', { session_id: sessionId }) as { assets?: AssetItem[] };
            if (result?.assets) {
                setAssets(result.assets);
            }
        } catch {
            // Engine not connected
        }
    };

    useEffect(() => {
        if (bridge.isConnected && sessionId) {
            refreshAssets();
        }
    }, [bridge.isConnected, sessionId]);

    return (
        <Panel
            title="Explorer"
            style={style}
            actions={
                <Button variant="ghost" size="icon" onClick={refreshAssets}>
                    🔄
                </Button>
            }
        >
            <ul style={{ listStyle: 'none', padding: '4px', margin: 0 }}>
                {assets.map(asset => (
                    <li
                        key={asset.id}
                        onClick={() => setSelectedId(asset.id)}
                        style={{
                            padding: '4px 8px',
                            cursor: 'pointer',
                            background: selectedId === asset.id
                                ? theme.listActiveSelectionBg
                                : 'transparent',
                            color: selectedId === asset.id
                                ? theme.listActiveSelectionFg
                                : theme.foreground,
                            borderRadius: '3px',
                            fontSize: '13px',
                            display: 'flex',
                            justifyContent: 'space-between',
                        }}
                    >
                        <span>{asset.name}</span>
                        <span style={{
                            color: selectedId === asset.id
                                ? theme.listActiveSelectionFg
                                : theme.foregroundSubtle,
                            fontSize: '11px',
                        }}>
                            {asset.type}
                        </span>
                    </li>
                ))}
                {assets.length === 0 && (
                    <li style={{
                        color: theme.foregroundSubtle,
                        fontSize: '12px',
                        padding: '12px 8px',
                        textAlign: 'center',
                    }}>
                        No assets loaded
                    </li>
                )}
            </ul>
        </Panel>
    );
};
