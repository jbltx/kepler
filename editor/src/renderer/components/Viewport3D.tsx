// 3D Viewport component — Vulkan RHI integration surface
// In production, this embeds the native Vulkan swapchain from the C++ engine daemon.
// The engine renders to an off-screen surface and shares it via shared memory / IPC.
import React, { CSSProperties } from 'react';
import { useTheme } from '../themes/ThemeProvider';

interface Viewport3DProps {
    style?: CSSProperties;
    onSelectEntity?: (entityId: string | null) => void;
}

export const Viewport3D: React.FC<Viewport3DProps> = ({ style, onSelectEntity }) => {
    const { theme } = useTheme();

    return (
        <div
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
                    Vulkan RHI renders to shared surface via engine daemon IPC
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
