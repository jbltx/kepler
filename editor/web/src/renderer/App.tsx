// Kepler Editor — Root Application Component
// Integrates themed UI (shadcn/ui-inspired), home page, and editor workspace
import React, { useState, useCallback } from 'react';
import { ThemeProvider } from './themes/ThemeProvider';
import { HomePage, type ProjectInfo } from './pages/HomePage';
import { EditorWorkspace } from './pages/EditorWorkspace';

// Application state
type AppView = 'home' | 'editor';

// Pick up `?project=<path>` from the kepler:// URL (set by the C++ shell when
// the editor was launched with --project) so we skip the HomePage and go
// straight to the editor workspace.
function readBootProject(): { path: string; name: string } | null {
    if (typeof window === 'undefined') return null;
    const params = new URLSearchParams(window.location.search);
    const path = params.get('project');
    if (!path) return null;
    const name = path.split('/').filter(Boolean).pop() || 'Project';
    return { path, name };
}

const AppContent: React.FC = () => {
    const boot = readBootProject();
    const [view, setView] = useState<AppView>(boot ? 'editor' : 'home');
    const [projectName, setProjectName] = useState(boot?.name ?? '');
    const [projectPath, setProjectPath] = useState(boot?.path ?? '');

    // Sample recent projects for demonstration
    const [recentProjects] = useState<ProjectInfo[]>([
        { name: 'FPS Prototype', path: '/projects/fps-prototype', lastOpened: '2 hours ago' },
        { name: 'Puzzle Game', path: '/projects/puzzle-game', lastOpened: 'Yesterday' },
        { name: 'Racing Demo', path: '/projects/racing-demo', lastOpened: '3 days ago' },
    ]);

    const handleCreateProject = useCallback((name: string, path: string) => {
        setProjectName(name);
        setProjectPath(path);
        setView('editor');
    }, []);

    const handleOpenProject = useCallback((path: string) => {
        if (path) {
            setProjectName(path.split('/').pop() || 'Project');
            setProjectPath(path);
        } else {
            // In production, this would open a file dialog
            setProjectName('Opened Project');
            setProjectPath('/projects/opened-project');
        }
        setView('editor');
    }, []);

    const handleCloseProject = useCallback(() => {
        setView('home');
        setProjectName('');
        setProjectPath('');
    }, []);

    if (view === 'home') {
        return (
            <HomePage
                recentProjects={recentProjects}
                onCreateProject={handleCreateProject}
                onOpenProject={handleOpenProject}
            />
        );
    }

    return (
        <EditorWorkspace
            projectName={projectName}
            projectPath={projectPath}
            onCloseProject={handleCloseProject}
        />
    );
};

export const App: React.FC = () => {
    return (
        <ThemeProvider defaultTheme="dark">
            <AppContent />
        </ThemeProvider>
    );
};
