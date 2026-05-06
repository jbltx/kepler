// 3D Viewport placeholder.
// In the new architecture (native shell + CEF), this region is the cutout where
// the C++ shell renders the engine viewport directly via Vulkan. The React tree
// keeps a transparent placeholder here so the layout still reserves the space.
import React, { CSSProperties } from 'react';
import { useTheme } from '../themes/ThemeProvider';

interface Viewport3DProps {
    style?: CSSProperties;
    sessionId?: string;
    bridge?: { call: (method: string, params?: Record<string, unknown>) => Promise<unknown> };
    onSelectEntity?: (entityId: string | null) => void;
}

export const Viewport3D: React.FC<Viewport3DProps> = ({ style, sessionId }) => {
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
                    Viewport
                </p>
                <p style={{ margin: '4px 0 0', fontSize: '12px', color: theme.foregroundSubtle }}>
                    {sessionId
                        ? 'Native viewport will render here once the C++ shell ships'
                        : 'Awaiting engine session'}
                </p>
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
