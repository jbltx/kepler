import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

// The web app is loaded by the C++ editor shell either:
//   - via a CEF custom scheme  (kepler://app/index.html)  in production, or
//   - via the Vite dev server  (http://localhost:5173/)   during development.
// Relative `base` keeps assets resolvable from both paths without rewriting.
export default defineConfig({
    root: '.',
    base: './',
    plugins: [react()],
    server: {
        port: 5173,
        strictPort: true,
    },
    build: {
        outDir: 'dist',
        emptyOutDir: true,
        sourcemap: true,
    },
});
