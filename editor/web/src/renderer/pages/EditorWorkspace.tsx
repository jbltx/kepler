// Kepler Editor — Editor Workspace
// Main editor layout with themed panels, Vulkan viewport, and AI assistant
import React, { useState, useEffect, useCallback, useRef } from 'react';
import { useTheme } from '../themes/ThemeProvider';
import { WebSocketBridge } from '../bridge/WebSocketBridge';
import { AssetBrowser } from '../components/AssetBrowser';
import { Viewport3D } from '../components/Viewport3D';
import { ChatPanel } from '../components/ChatPanel';
import { PropertyEditor } from '../components/PropertyEditor';
import { Button } from '../components/ui/Button';
import { Badge } from '../components/ui/Badge';
import type { SessionOpenResult } from '../../shared/types';

interface EditorWorkspaceProps {
    projectName: string;
    projectPath: string;
    onCloseProject: () => void;
}

export const EditorWorkspace: React.FC<EditorWorkspaceProps> = ({
    projectName,
    projectPath,
    onCloseProject,
}) => {
    const { theme, themeName, toggleTheme } = useTheme();
    const [bridge] = useState(() => new WebSocketBridge('ws://127.0.0.1:9090'));
    const [connected, setConnected] = useState(false);
    const [sessionId, setSessionId] = useState<string | null>(null);
    const [selectedEntityId, setSelectedEntityId] = useState<string | null>(null);
    const sessionIdRef = useRef<string | null>(null);

    // Keep ref in sync so the cleanup closure always sees the latest value
    useEffect(() => { sessionIdRef.current = sessionId; }, [sessionId]);

    const openSession = useCallback(async () => {
        try {
            const result = await bridge.call('session.open', { project_path: projectPath }) as SessionOpenResult;
            setSessionId(result.session_id);
        } catch {
            setSessionId(null);
        }
    }, [bridge, projectPath]);

    useEffect(() => {
        bridge.onConnectionChange = (isConnected) => {
            setConnected(isConnected);
            if (isConnected) {
                openSession();
            } else {
                setSessionId(null);
            }
        };
        bridge.connect();
        return () => {
            if (sessionIdRef.current) {
                bridge.call('session.close', { session_id: sessionIdRef.current }).catch(() => {});
            }
            bridge.disconnect();
        };
    }, [bridge, openSession]);

    return (
        <div style={{
            display: 'flex',
            flexDirection: 'column',
            height: '100vh',
            background: 'transparent',
            color: theme.foreground,
            fontFamily: '-apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif',
        }}>
            {/* Title bar */}
            <div style={{
                display: 'flex',
                alignItems: 'center',
                justifyContent: 'space-between',
                padding: '0 12px',
                height: '36px',
                background: theme.titleBarBg,
                borderBottom: `1px solid ${theme.border}`,
                fontSize: '13px',
            }}>
                <div style={{
                    display: 'flex',
                    alignItems: 'center',
                    gap: '12px',
                }}>
                    <span style={{ fontSize: '14px' }}>🚀</span>
                    <span style={{ fontWeight: 600 }}>Kepler</span>
                    <span style={{ color: theme.foregroundMuted }}>—</span>
                    <span>{projectName}</span>
                </div>
                <div style={{
                    display: 'flex',
                    alignItems: 'center',
                    gap: '8px',
                }}>
                    <Badge variant={connected ? (sessionId ? 'success' : 'warning') : 'error'}>
                        {connected ? (sessionId ? 'Engine Connected' : 'Connecting...') : 'Engine Offline'}
                    </Badge>
                    <Button variant="ghost" size="sm" onClick={toggleTheme}>
                        {themeName === 'dark' ? '☀️' : '🌙'}
                    </Button>
                    <Button variant="ghost" size="sm" onClick={onCloseProject}>
                        ✕
                    </Button>
                </div>
            </div>

            {/* Main content */}
            <div style={{ display: 'flex', flex: 1, overflow: 'hidden' }}>
                {/* Left sidebar — Asset Browser */}
                <AssetBrowser
                    bridge={bridge}
                    sessionId={sessionId}
                    style={{
                        width: '240px',
                        borderRight: `1px solid ${theme.border}`,
                        background: theme.editorBg,
                    }}
                />

                {/* Center — 3D Viewport with Vulkan integration */}
                <Viewport3D
                    style={{ flex: 1 }}
                    sessionId={sessionId ?? undefined}
                    bridge={bridge}
                    onSelectEntity={setSelectedEntityId}
                />

                {/* Right sidebar — Properties + AI Chat */}
                <div style={{
                    width: '300px',
                    display: 'flex',
                    flexDirection: 'column',
                    borderLeft: `1px solid ${theme.border}`,
                    background: theme.editorBg,
                }}>
                    <PropertyEditor
                        entityId={selectedEntityId}
                        bridge={bridge}
                        sessionId={sessionId}
                        style={{ flex: 1 }}
                    />
                    <ChatPanel
                        bridge={bridge}
                        sessionId={sessionId}
                        style={{
                            flex: 1,
                            borderTop: `1px solid ${theme.border}`,
                        }}
                    />
                </div>
            </div>

            {/* Status bar */}
            <div style={{
                display: 'flex',
                alignItems: 'center',
                justifyContent: 'space-between',
                padding: '0 12px',
                height: '24px',
                background: theme.statusBarBg,
                color: '#ffffff',
                fontSize: '11px',
            }}>
                <div style={{ display: 'flex', gap: '16px' }}>
                    <span>📁 {projectPath}</span>
                    <span>🎮 Vulkan RHI</span>
                </div>
                <div style={{ display: 'flex', gap: '16px' }}>
                    <span>Session: {sessionId ? sessionId.slice(0, 8) : 'None'}</span>
                    <span>FPS: 60</span>
                    <span>Entities: 0</span>
                </div>
            </div>
        </div>
    );
};
