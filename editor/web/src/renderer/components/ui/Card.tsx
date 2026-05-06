// Kepler Editor — Card component (shadcn/ui-inspired)
import React, { type CSSProperties, type ReactNode } from 'react';
import { useTheme } from '../../themes/ThemeProvider';

interface CardProps {
    children: ReactNode;
    style?: CSSProperties;
    onClick?: () => void;
    hoverable?: boolean;
}

export const Card: React.FC<CardProps> = ({ children, style, onClick, hoverable = false }) => {
    const { theme } = useTheme();

    const cardStyle: CSSProperties = {
        background: theme.sidebarBg,
        border: `1px solid ${theme.border}`,
        borderRadius: '6px',
        padding: '16px',
        cursor: onClick || hoverable ? 'pointer' : 'default',
        transition: 'border-color 0.15s, box-shadow 0.15s',
        ...style,
    };

    return (
        <div style={cardStyle} onClick={onClick}>
            {children}
        </div>
    );
};

interface CardHeaderProps {
    children: ReactNode;
    style?: CSSProperties;
}

export const CardHeader: React.FC<CardHeaderProps> = ({ children, style }) => {
    const { theme } = useTheme();

    return (
        <div style={{
            marginBottom: '12px',
            paddingBottom: '12px',
            borderBottom: `1px solid ${theme.borderSubtle}`,
            ...style,
        }}>
            {children}
        </div>
    );
};

interface CardTitleProps {
    children: ReactNode;
    style?: CSSProperties;
}

export const CardTitle: React.FC<CardTitleProps> = ({ children, style }) => {
    const { theme } = useTheme();

    return (
        <h3 style={{
            margin: 0,
            fontSize: '14px',
            fontWeight: 600,
            color: theme.foreground,
            ...style,
        }}>
            {children}
        </h3>
    );
};

interface CardDescriptionProps {
    children: ReactNode;
    style?: CSSProperties;
}

export const CardDescription: React.FC<CardDescriptionProps> = ({ children, style }) => {
    const { theme } = useTheme();

    return (
        <p style={{
            margin: '4px 0 0',
            fontSize: '12px',
            color: theme.foregroundMuted,
            ...style,
        }}>
            {children}
        </p>
    );
};
