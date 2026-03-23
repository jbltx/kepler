// Kepler Editor — Preload Script
// Exposes native window handle and other IPC methods to the renderer process
// via Electron's contextBridge (context isolation safe).

import { contextBridge, ipcRenderer } from 'electron';

contextBridge.exposeInMainWorld('keplerNative', {
    getNativeWindowHandle: (): Promise<Buffer | null> =>
        ipcRenderer.invoke('get-native-window-handle'),
});
