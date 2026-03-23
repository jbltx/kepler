// 3D Viewport component — placeholder for WebGPU/Three.js rendering
import React, { CSSProperties } from 'react';

interface Viewport3DProps {
    style?: CSSProperties;
    onSelectEntity?: (entityId: string | null) => void;
}

export const Viewport3D: React.FC<Viewport3DProps> = ({ style, onSelectEntity }) => {
    return (
        <div
            style={{
                ...style,
                display: 'flex',
                alignItems: 'center',
                justifyContent: 'center',
                background: '#11111b',
                color: '#585b70',
                position: 'relative',
            }}
        >
            <div style={{ textAlign: 'center' }}>
                <div style={{ fontSize: '48px', marginBottom: '16px' }}>🎮</div>
                <p style={{ margin: 0, fontSize: '14px' }}>3D Viewport</p>
                <p style={{ margin: '4px 0 0', fontSize: '12px', color: '#45475a' }}>
                    WebGPU / Three.js rendering will be integrated here
                </p>
            </div>
            {/* Grid overlay */}
            <div style={{
                position: 'absolute',
                inset: 0,
                backgroundImage: `
                    linear-gradient(rgba(69,71,90,0.1) 1px, transparent 1px),
                    linear-gradient(90deg, rgba(69,71,90,0.1) 1px, transparent 1px)
                `,
                backgroundSize: '40px 40px',
                pointerEvents: 'none',
            }} />
        </div>
    );
};
