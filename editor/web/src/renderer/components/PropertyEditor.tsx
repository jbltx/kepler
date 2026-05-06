// Property Editor component — inspects and edits selected entity properties
import React, { CSSProperties } from 'react';
import { useTheme } from '../themes/ThemeProvider';
import { WebSocketBridge } from '../bridge/WebSocketBridge';
import { Panel } from './ui/Panel';
import { Input } from './ui/Input';

interface PropertyEditorProps {
    entityId: string | null;
    bridge: WebSocketBridge;
    sessionId: string | null;
    style?: CSSProperties;
}

export const PropertyEditor: React.FC<PropertyEditorProps> = ({ entityId, bridge, sessionId, style }) => {
    const { theme } = useTheme();

    return (
        <Panel title="Properties" style={style}>
            <div style={{ padding: '8px 12px' }}>
                {entityId ? (
                    <div style={{ fontSize: '13px' }}>
                        <div style={{ marginBottom: '12px' }}>
                            <Input label="Entity ID" value={entityId} readOnly />
                        </div>
                        <div style={{ marginBottom: '8px' }}>
                            <label style={{
                                display: 'block',
                                fontSize: '11px',
                                color: theme.foregroundMuted,
                                marginBottom: '4px',
                                textTransform: 'uppercase',
                                letterSpacing: '0.5px',
                            }}>
                                Position
                            </label>
                            <div style={{
                                display: 'grid',
                                gridTemplateColumns: '1fr 1fr 1fr',
                                gap: '4px',
                            }}>
                                {['X', 'Y', 'Z'].map(axis => (
                                    <Input
                                        key={axis}
                                        placeholder={axis}
                                        style={{ textAlign: 'center' }}
                                    />
                                ))}
                            </div>
                        </div>
                        <div style={{ marginBottom: '8px' }}>
                            <label style={{
                                display: 'block',
                                fontSize: '11px',
                                color: theme.foregroundMuted,
                                marginBottom: '4px',
                                textTransform: 'uppercase',
                                letterSpacing: '0.5px',
                            }}>
                                Rotation
                            </label>
                            <div style={{
                                display: 'grid',
                                gridTemplateColumns: '1fr 1fr 1fr',
                                gap: '4px',
                            }}>
                                {['X', 'Y', 'Z'].map(axis => (
                                    <Input
                                        key={axis}
                                        placeholder={axis}
                                        style={{ textAlign: 'center' }}
                                    />
                                ))}
                            </div>
                        </div>
                        <div style={{ marginBottom: '8px' }}>
                            <label style={{
                                display: 'block',
                                fontSize: '11px',
                                color: theme.foregroundMuted,
                                marginBottom: '4px',
                                textTransform: 'uppercase',
                                letterSpacing: '0.5px',
                            }}>
                                Scale
                            </label>
                            <div style={{
                                display: 'grid',
                                gridTemplateColumns: '1fr 1fr 1fr',
                                gap: '4px',
                            }}>
                                {['X', 'Y', 'Z'].map(axis => (
                                    <Input
                                        key={axis}
                                        placeholder={axis}
                                        defaultValue="1"
                                        style={{ textAlign: 'center' }}
                                    />
                                ))}
                            </div>
                        </div>
                    </div>
                ) : (
                    <p style={{
                        color: theme.foregroundSubtle,
                        fontSize: '12px',
                        textAlign: 'center',
                        padding: '16px 0',
                    }}>
                        Select an entity to edit its properties
                    </p>
                )}
            </div>
        </Panel>
    );
};
