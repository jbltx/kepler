// Kepler Editor — Panel component (shadcn/ui-inspired)
import React, { type CSSProperties, type ReactNode } from 'react';
import { useTheme } from '../../themes/ThemeProvider';

interface PanelProps {
    title: string;
    children: ReactNode;
    style?: CSSProperties;
    actions?: ReactNode;
}

export const Panel: React.FC<PanelProps> = ({ title, children, style, actions }) => {
    const { theme } = useTheme();

    return (
        <div style={{
            display: 'flex',
            flexDirection: 'column',
            background: theme.sidebarBg,
            color: theme.foreground,
            overflow: 'hidden',
            ...style,
        }}>
            <div style={{
                display: 'flex',
                alignItems: 'center',
                justifyContent: 'space-between',
                padding: '8px 12px',
                borderBottom: `1px solid ${theme.border}`,
                minHeight: '32px',
            }}>
                <h3 style={{
                    margin: 0,
                    fontSize: '11px',
                    fontWeight: 600,
                    textTransform: 'uppercase',
                    letterSpacing: '0.5px',
                    color: theme.foregroundMuted,
                }}>
                    {title}
                </h3>
                {actions && <div style={{ display: 'flex', gap: '4px' }}>{actions}</div>}
            </div>
            <div style={{ flex: 1, overflow: 'auto' }}>
                {children}
            </div>
        </div>
    );
};
