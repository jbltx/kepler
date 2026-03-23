// Kepler Editor — Badge component (shadcn/ui-inspired)
import React, { type CSSProperties, type ReactNode } from 'react';
import { useTheme } from '../../themes/ThemeProvider';

export type BadgeVariant = 'default' | 'success' | 'warning' | 'error' | 'info';

interface BadgeProps {
    children: ReactNode;
    variant?: BadgeVariant;
    style?: CSSProperties;
}

export const Badge: React.FC<BadgeProps> = ({ children, variant = 'default', style }) => {
    const { theme } = useTheme();

    const variantColors: Record<BadgeVariant, { bg: string; fg: string }> = {
        default: { bg: theme.inputBg, fg: theme.foreground },
        success: { bg: theme.successFg + '20', fg: theme.successFg },
        warning: { bg: theme.warningFg + '20', fg: theme.warningFg },
        error: { bg: theme.errorFg + '20', fg: theme.errorFg },
        info: { bg: theme.infoFg + '20', fg: theme.infoFg },
    };

    const colors = variantColors[variant];

    return (
        <span style={{
            display: 'inline-flex',
            alignItems: 'center',
            padding: '2px 8px',
            fontSize: '11px',
            fontWeight: 500,
            borderRadius: '10px',
            background: colors.bg,
            color: colors.fg,
            ...style,
        }}>
            {children}
        </span>
    );
};
