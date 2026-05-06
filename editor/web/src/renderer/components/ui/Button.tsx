// Kepler Editor — Button component (shadcn/ui-inspired)
import React, { type CSSProperties, type ButtonHTMLAttributes } from 'react';
import { useTheme } from '../../themes/ThemeProvider';

export type ButtonVariant = 'default' | 'secondary' | 'ghost' | 'destructive' | 'outline';
export type ButtonSize = 'sm' | 'md' | 'lg' | 'icon';

interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
    variant?: ButtonVariant;
    size?: ButtonSize;
}

export const Button: React.FC<ButtonProps> = ({
    variant = 'default',
    size = 'md',
    style,
    children,
    ...props
}) => {
    const { theme } = useTheme();

    const sizeStyles: Record<ButtonSize, CSSProperties> = {
        sm: { padding: '4px 8px', fontSize: '12px', height: '28px' },
        md: { padding: '6px 12px', fontSize: '13px', height: '32px' },
        lg: { padding: '8px 16px', fontSize: '14px', height: '36px' },
        icon: { padding: '6px', fontSize: '13px', height: '32px', width: '32px' },
    };

    const variantStyles: Record<ButtonVariant, CSSProperties> = {
        default: {
            background: theme.buttonBg,
            color: theme.buttonFg,
            border: 'none',
        },
        secondary: {
            background: theme.inputBg,
            color: theme.foreground,
            border: `1px solid ${theme.border}`,
        },
        ghost: {
            background: 'transparent',
            color: theme.foreground,
            border: 'none',
        },
        destructive: {
            background: theme.errorFg,
            color: '#ffffff',
            border: 'none',
        },
        outline: {
            background: 'transparent',
            color: theme.foreground,
            border: `1px solid ${theme.border}`,
        },
    };

    const baseStyle: CSSProperties = {
        display: 'inline-flex',
        alignItems: 'center',
        justifyContent: 'center',
        borderRadius: '4px',
        cursor: props.disabled ? 'not-allowed' : 'pointer',
        opacity: props.disabled ? 0.5 : 1,
        fontFamily: 'inherit',
        gap: '6px',
        transition: 'background 0.15s, opacity 0.15s',
        ...sizeStyles[size],
        ...variantStyles[variant],
        ...style,
    };

    return (
        <button style={baseStyle} {...props}>
            {children}
        </button>
    );
};
