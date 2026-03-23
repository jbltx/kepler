// Asset Browser component — displays and manages project assets
import React, { useState, useEffect, CSSProperties } from 'react';
import { WebSocketBridge } from '../bridge/WebSocketBridge';

interface AssetBrowserProps {
    bridge: WebSocketBridge;
    style?: CSSProperties;
}

interface AssetItem {
    id: string;
    name: string;
    type: string;
}

export const AssetBrowser: React.FC<AssetBrowserProps> = ({ bridge, style }) => {
    const [assets, setAssets] = useState<AssetItem[]>([]);
    const [selectedId, setSelectedId] = useState<string | null>(null);

    const refreshAssets = async () => {
        try {
            const result = await bridge.call('asset.list') as { assets?: AssetItem[] };
            if (result?.assets) {
                setAssets(result.assets);
            }
        } catch {
            // Engine not connected
        }
    };

    useEffect(() => {
        if (bridge.isConnected) {
            refreshAssets();
        }
    }, [bridge.isConnected]);

    return (
        <div style={{ ...style, padding: '8px', background: '#181825', color: '#cdd6f4', overflowY: 'auto' }}>
            <h3 style={{ margin: '0 0 8px', fontSize: '13px', textTransform: 'uppercase', color: '#a6adc8' }}>
                Assets
            </h3>
            <button onClick={refreshAssets} style={{ marginBottom: '8px', cursor: 'pointer' }}>
                Refresh
            </button>
            <ul style={{ listStyle: 'none', padding: 0, margin: 0 }}>
                {assets.map(asset => (
                    <li
                        key={asset.id}
                        onClick={() => setSelectedId(asset.id)}
                        style={{
                            padding: '4px 8px',
                            cursor: 'pointer',
                            background: selectedId === asset.id ? '#313244' : 'transparent',
                            borderRadius: '4px',
                            fontSize: '13px',
                        }}
                    >
                        {asset.name} <span style={{ color: '#6c7086' }}>({asset.type})</span>
                    </li>
                ))}
                {assets.length === 0 && (
                    <li style={{ color: '#6c7086', fontSize: '12px' }}>No assets loaded</li>
                )}
            </ul>
        </div>
    );
};
