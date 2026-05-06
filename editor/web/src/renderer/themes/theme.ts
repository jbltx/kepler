// Kepler Editor — VSCode-inspired theme system (dark and light)
// Provides CSS custom properties for all UI components

export interface ThemeColors {
    // Editor chrome
    editorBg: string;
    sidebarBg: string;
    activityBarBg: string;
    panelBg: string;
    titleBarBg: string;
    statusBarBg: string;

    // Text
    foreground: string;
    foregroundMuted: string;
    foregroundSubtle: string;

    // Borders
    border: string;
    borderSubtle: string;

    // Interactive
    buttonBg: string;
    buttonFg: string;
    buttonHoverBg: string;
    inputBg: string;
    inputBorder: string;
    inputFg: string;

    // Selection
    selectionBg: string;
    listActiveSelectionBg: string;
    listActiveSelectionFg: string;
    listHoverBg: string;

    // Accent
    accent: string;
    accentFg: string;

    // Status
    successFg: string;
    warningFg: string;
    errorFg: string;
    infoFg: string;

    // Viewport
    viewportBg: string;
    viewportGrid: string;
}

export const darkTheme: ThemeColors = {
    editorBg: '#1e1e1e',
    sidebarBg: '#252526',
    activityBarBg: '#333333',
    panelBg: '#1e1e1e',
    titleBarBg: '#3c3c3c',
    statusBarBg: '#007acc',

    foreground: '#cccccc',
    foregroundMuted: '#969696',
    foregroundSubtle: '#6a6a6a',

    border: '#474747',
    borderSubtle: '#3c3c3c',

    buttonBg: '#0e639c',
    buttonFg: '#ffffff',
    buttonHoverBg: '#1177bb',
    inputBg: '#3c3c3c',
    inputBorder: '#474747',
    inputFg: '#cccccc',

    selectionBg: '#264f78',
    listActiveSelectionBg: '#094771',
    listActiveSelectionFg: '#ffffff',
    listHoverBg: '#2a2d2e',

    accent: '#007acc',
    accentFg: '#ffffff',

    successFg: '#4ec9b0',
    warningFg: '#cca700',
    errorFg: '#f44747',
    infoFg: '#3794ff',

    viewportBg: '#1a1a1a',
    viewportGrid: 'rgba(255,255,255,0.04)',
};

export const lightTheme: ThemeColors = {
    editorBg: '#ffffff',
    sidebarBg: '#f3f3f3',
    activityBarBg: '#2c2c2c',
    panelBg: '#ffffff',
    titleBarBg: '#dddddd',
    statusBarBg: '#007acc',

    foreground: '#333333',
    foregroundMuted: '#616161',
    foregroundSubtle: '#999999',

    border: '#e5e5e5',
    borderSubtle: '#ececec',

    buttonBg: '#007acc',
    buttonFg: '#ffffff',
    buttonHoverBg: '#0062a3',
    inputBg: '#ffffff',
    inputBorder: '#cecece',
    inputFg: '#333333',

    selectionBg: '#add6ff',
    listActiveSelectionBg: '#0060c0',
    listActiveSelectionFg: '#ffffff',
    listHoverBg: '#e8e8e8',

    accent: '#007acc',
    accentFg: '#ffffff',

    successFg: '#388a34',
    warningFg: '#bf8803',
    errorFg: '#e51400',
    infoFg: '#1a85ff',

    viewportBg: '#f0f0f0',
    viewportGrid: 'rgba(0,0,0,0.06)',
};

export type ThemeName = 'dark' | 'light';

export function getTheme(name: ThemeName): ThemeColors {
    return name === 'dark' ? darkTheme : lightTheme;
}
