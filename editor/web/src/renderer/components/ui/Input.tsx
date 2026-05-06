// Kepler Editor — Input component (shadcn/ui-inspired)
import React, { type CSSProperties, type InputHTMLAttributes } from 'react';
import { useTheme } from '../../themes/ThemeProvider';

interface InputProps extends InputHTMLAttributes<HTMLInputElement> {
    label?: string;
}

export const Input: React.FC<InputProps> = ({ label, style, ...props }) => {
    const { theme } = useTheme();

    const inputStyle: CSSProperties = {
        width: '100%',
        padding: '6px 10px',
        fontSize: '13px',
        fontFamily: 'inherit',
        background: theme.inputBg,
        border: `1px solid ${theme.inputBorder}`,
        borderRadius: '4px',
        color: theme.inputFg,
        outline: 'none',
        boxSizing: 'border-box',
        ...style,
    };

    const labelStyle: CSSProperties = {
        display: 'block',
        fontSize: '11px',
        color: theme.foregroundMuted,
        marginBottom: '4px',
        textTransform: 'uppercase',
        letterSpacing: '0.5px',
    };

    return (
        <div>
            {label && <label style={labelStyle}>{label}</label>}
            <input style={inputStyle} {...props} />
        </div>
    );
};
