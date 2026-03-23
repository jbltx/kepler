// Kepler Editor — Theme context provider
import React, { createContext, useContext, useState, useCallback, type ReactNode } from 'react';
import { getTheme, type ThemeColors, type ThemeName } from './theme';

interface ThemeContextValue {
    theme: ThemeColors;
    themeName: ThemeName;
    toggleTheme: () => void;
    setTheme: (name: ThemeName) => void;
}

const ThemeContext = createContext<ThemeContextValue>({
    theme: getTheme('dark'),
    themeName: 'dark',
    toggleTheme: () => {},
    setTheme: () => {},
});

export const useTheme = () => useContext(ThemeContext);

interface ThemeProviderProps {
    children: ReactNode;
    defaultTheme?: ThemeName;
}

export const ThemeProvider: React.FC<ThemeProviderProps> = ({ children, defaultTheme = 'dark' }) => {
    const [themeName, setThemeName] = useState<ThemeName>(defaultTheme);

    const toggleTheme = useCallback(() => {
        setThemeName(prev => prev === 'dark' ? 'light' : 'dark');
    }, []);

    const setTheme = useCallback((name: ThemeName) => {
        setThemeName(name);
    }, []);

    const theme = getTheme(themeName);

    return (
        <ThemeContext.Provider value={{ theme, themeName, toggleTheme, setTheme }}>
            {children}
        </ThemeContext.Provider>
    );
};
