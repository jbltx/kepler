// Property Editor component — inspects and edits selected entity properties
import React, { CSSProperties } from 'react';
import { WebSocketBridge } from '../bridge/WebSocketBridge';

interface PropertyEditorProps {
    entityId: string | null;
    bridge: WebSocketBridge;
    style?: CSSProperties;
}

export const PropertyEditor: React.FC<PropertyEditorProps> = ({ entityId, bridge, style }) => {
    return (
        <div style={{ ...style, padding: '8px', background: '#181825', color: '#cdd6f4', overflowY: 'auto' }}>
            <h3 style={{ margin: '0 0 8px', fontSize: '13px', textTransform: 'uppercase', color: '#a6adc8' }}>
                Properties
            </h3>
            {entityId ? (
                <div style={{ fontSize: '13px' }}>
                    <div style={{ marginBottom: '8px' }}>
                        <label style={{ color: '#a6adc8', fontSize: '11px' }}>Entity ID</label>
                        <div style={{ fontFamily: 'monospace', fontSize: '12px' }}>{entityId}</div>
                    </div>
                    <div style={{ marginBottom: '8px' }}>
                        <label style={{ color: '#a6adc8', fontSize: '11px' }}>Transform</label>
                        <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr 1fr', gap: '4px', marginTop: '4px' }}>
                            {['X', 'Y', 'Z'].map(axis => (
                                <input
                                    key={axis}
                                    placeholder={axis}
                                    style={{ padding: '4px', background: '#1e1e2e', border: '1px solid #313244', borderRadius: '2px', color: '#cdd6f4', width: '100%' }}
                                />
                            ))}
                        </div>
                    </div>
                </div>
            ) : (
                <p style={{ color: '#6c7086', fontSize: '12px' }}>Select an entity to edit its properties</p>
            )}
        </div>
    );
};
