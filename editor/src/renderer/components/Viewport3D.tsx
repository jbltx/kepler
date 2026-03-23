// 3D Viewport component — Vulkan RHI integration surface
// The daemon creates a native child window (Vulkan surface) overlaying this div.
// This component tracks its bounds and communicates with the daemon via WebSocket.
import React, { CSSProperties, useRef, useEffect, useCallback } from 'react';
import { useTheme } from '../themes/ThemeProvider';
import type { ViewportBounds } from '../../shared/types';

interface Viewport3DProps {
    style?: CSSProperties;
    sessionId?: string;
    bridge?: { call: (method: string, params?: Record<string, unknown>) => Promise<unknown> };
    onSelectEntity?: (entityId: string | null) => void;
}

export const Viewport3D: React.FC<Viewport3DProps> = ({ style, sessionId, bridge, onSelectEntity }) => {
    const { theme } = useTheme();
    const containerRef = useRef<HTMLDivElement>(null);
    const attachedRef = useRef(false);

    const getBounds = useCallback((): ViewportBounds | null => {
        if (!containerRef.current) return null;
        const rect = containerRef.current.getBoundingClientRect();
        return {
            x: Math.round(rect.left),
            y: Math.round(rect.top),
            width: Math.round(rect.width),
            height: Math.round(rect.height),
        };
    }, []);

    // Attach viewport when session is available.
    useEffect(() => {
        if (!sessionId || !bridge || attachedRef.current) return;

        const attachViewport = async () => {
            const handle = await window.keplerNative?.getNativeWindowHandle();
            if (!handle) return;

            const bounds = getBounds();
            if (!bounds) return;

            // Convert Buffer to numeric handle value for the daemon.
            const handleValue = handle.readUIntLE?.(0, handle.length) ?? 0;

            try {
                await bridge.call('viewport.attach', {
                    session_id: sessionId,
                    parent_handle: handleValue,
                    bounds,
                });
                attachedRef.current = true;
            } catch {
                // Daemon may not be running yet — will retry on reconnect.
            }
        };

        attachViewport();

        return () => {
            if (attachedRef.current && bridge) {
                bridge.call('viewport.detach', { session_id: sessionId }).catch(() => {});
                attachedRef.current = false;
            }
        };
    }, [sessionId, bridge, getBounds]);

    // Track resize and report bounds to daemon.
    useEffect(() => {
        if (!containerRef.current || !sessionId || !bridge) return;

        const observer = new ResizeObserver(() => {
            if (!attachedRef.current) return;
            const bounds = getBounds();
            if (!bounds) return;

            bridge.call('viewport.resize', { session_id: sessionId, bounds }).catch(() => {});
        });

        observer.observe(containerRef.current);
        return () => observer.disconnect();
    }, [sessionId, bridge, getBounds]);

    return (
        <div
            ref={containerRef}
            style={{
                ...style,
                display: 'flex',
                alignItems: 'center',
                justifyContent: 'center',
                background: theme.viewportBg,
                color: theme.foregroundSubtle,
                position: 'relative',
            }}
        >
            <div style={{ textAlign: 'center' }}>
                <div style={{ fontSize: '48px', marginBottom: '16px' }}>🎮</div>
                <p style={{ margin: 0, fontSize: '14px', color: theme.foregroundMuted }}>
                    Vulkan Viewport
                </p>
                <p style={{ margin: '4px 0 0', fontSize: '12px', color: theme.foregroundSubtle }}>
                    {sessionId
                        ? 'Native child window renders via engine daemon'
                        : 'Vulkan RHI renders to shared surface via engine daemon IPC'}
                </p>
                <div style={{
                    marginTop: '12px',
                    padding: '6px 12px',
                    background: theme.accent + '15',
                    borderRadius: '4px',
                    fontSize: '11px',
                    color: theme.accent,
                }}>
                    Backend: Vulkan • Resolution: 1920×1080
                </div>
            </div>
            {/* Grid overlay */}
            <div style={{
                position: 'absolute',
                inset: 0,
                backgroundImage: `
                    linear-gradient(${theme.viewportGrid} 1px, transparent 1px),
                    linear-gradient(90deg, ${theme.viewportGrid} 1px, transparent 1px)
                `,
                backgroundSize: '40px 40px',
                pointerEvents: 'none',
            }} />
        </div>
    );
};
