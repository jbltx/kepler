// Kepler Editor — Root Application Component
// Integrates themed UI (shadcn/ui-inspired), home page, and editor workspace
import React, { useState, useCallback } from 'react';
import { ThemeProvider } from './themes/ThemeProvider';
import { HomePage, type ProjectInfo } from './pages/HomePage';
import { EditorWorkspace } from './pages/EditorWorkspace';

// Application state
type AppView = 'home' | 'editor';

const AppContent: React.FC = () => {
    const [view, setView] = useState<AppView>('home');
    const [projectName, setProjectName] = useState('');
    const [projectPath, setProjectPath] = useState('');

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
