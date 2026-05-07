// 3D Viewport — transparent cutout where the C++ shell renders the engine
// viewport via Vulkan. The native KeplerCefContainer + UI overlay composite
// the React tree on top, with this region left empty so the engine shows
// through. We publish the div's rect (as fractions of the OS window) via
// `viewport.set_bounds`, and the C++ scissor restricts scene rendering to
// that region. `pointer-events: none` so SDL receives clicks here natively
// (engine input), while clicks on opaque React panels still go through CEF.
import React, { CSSProperties, useEffect, useRef } from 'react';

interface Viewport3DProps {
    style?: CSSProperties;
    sessionId?: string;
    bridge?: { call: (method: string, params?: Record<string, unknown>) => Promise<unknown> };
    onSelectEntity?: (entityId: string | null) => void;
}

export const Viewport3D: React.FC<Viewport3DProps> = ({ style, bridge }) => {
    const ref = useRef<HTMLDivElement>(null);

    useEffect(() => {
        if (!bridge) return;
        const node = ref.current;
        if (!node) return;

        let rafHandle: number | null = null;
        const publish = () => {
            rafHandle = null;
            const r = node.getBoundingClientRect();
            const W = window.innerWidth, H = window.innerHeight;
            if (W <= 0 || H <= 0) return;
            bridge.call('viewport.set_bounds', {
                x: r.left / W,
                y: r.top / H,
                w: r.width / W,
                h: r.height / H,
            }).catch(() => { /* swallow — one bad RPC shouldn't break the loop */ });
        };
        const schedule = () => {
            if (rafHandle !== null) return;
            rafHandle = requestAnimationFrame(publish);
        };

        schedule();
        const observer = new ResizeObserver(schedule);
        observer.observe(node);
        window.addEventListener('resize', schedule);

        return () => {
            if (rafHandle !== null) cancelAnimationFrame(rafHandle);
            observer.disconnect();
            window.removeEventListener('resize', schedule);
            // Restore full-window scissor on unmount (HMR / route changes).
            bridge.call('viewport.set_bounds', { x: 0, y: 0, w: 1, h: 1 })
                .catch(() => {});
        };
    }, [bridge]);

    return (
        <div
            ref={ref}
            style={{
                ...style,
                background: 'transparent',
                pointerEvents: 'none',
                position: 'relative',
            }}
        />
    );
};
