// Kepler Editor — Home Page
// Displayed when no project is open. Allows creating new or opening existing projects.
import React, { useState } from 'react';
import { useTheme } from '../themes/ThemeProvider';
import { Button } from '../components/ui/Button';
import { Input } from '../components/ui/Input';
import { Card, CardHeader, CardTitle, CardDescription } from '../components/ui/Card';

export interface ProjectInfo {
    name: string;
    path: string;
    lastOpened?: string;
}

interface HomePageProps {
    recentProjects?: ProjectInfo[];
    onCreateProject: (name: string, path: string) => void;
    onOpenProject: (path: string) => void;
}

export const HomePage: React.FC<HomePageProps> = ({
    recentProjects = [],
    onCreateProject,
    onOpenProject,
}) => {
    const { theme, themeName, toggleTheme } = useTheme();
    const [showNewProject, setShowNewProject] = useState(false);
    const [projectName, setProjectName] = useState('');
    const [projectPath, setProjectPath] = useState('');

    const handleCreate = () => {
        if (projectName.trim() && projectPath.trim()) {
            onCreateProject(projectName.trim(), projectPath.trim());
        }
    };

    return (
        <div style={{
            display: 'flex',
            flexDirection: 'column',
            height: '100vh',
            background: theme.editorBg,
            color: theme.foreground,
        }}>
            {/* Title bar */}
            <div style={{
                display: 'flex',
                alignItems: 'center',
                justifyContent: 'space-between',
                padding: '12px 24px',
                background: theme.titleBarBg,
                borderBottom: `1px solid ${theme.border}`,
            }}>
                <div style={{ display: 'flex', alignItems: 'center', gap: '12px' }}>
                    <span style={{ fontSize: '20px' }}>🚀</span>
                    <span style={{ fontSize: '14px', fontWeight: 600 }}>Kepler Engine</span>
                    <span style={{ fontSize: '11px', color: theme.foregroundMuted }}>v0.1.0</span>
                </div>
                <Button variant="ghost" size="sm" onClick={toggleTheme}>
                    {themeName === 'dark' ? '☀️ Light' : '🌙 Dark'}
                </Button>
            </div>

            {/* Main content */}
            <div style={{
                flex: 1,
                display: 'flex',
                alignItems: 'center',
                justifyContent: 'center',
                padding: '48px',
            }}>
                <div style={{ maxWidth: '640px', width: '100%' }}>
                    {!showNewProject ? (
                        <>
                            <h1 style={{
                                fontSize: '28px',
                                fontWeight: 300,
                                marginBottom: '8px',
                                color: theme.foreground,
                            }}>
                                Welcome to Kepler
                            </h1>
                            <p style={{
                                fontSize: '14px',
                                color: theme.foregroundMuted,
                                marginBottom: '32px',
                            }}>
                                AI-first collaborative 3D game engine
                            </p>

                            <div style={{ display: 'flex', gap: '12px', marginBottom: '32px' }}>
                                <Button variant="default" size="lg" onClick={() => setShowNewProject(true)}>
                                    ✨ New Project
                                </Button>
                                <Button variant="outline" size="lg" onClick={() => onOpenProject('')}>
                                    📂 Open Project
                                </Button>
                            </div>

                            {recentProjects.length > 0 && (
                                <div>
                                    <h2 style={{
                                        fontSize: '12px',
                                        fontWeight: 600,
                                        textTransform: 'uppercase',
                                        letterSpacing: '0.5px',
                                        color: theme.foregroundMuted,
                                        marginBottom: '12px',
                                    }}>
                                        Recent Projects
                                    </h2>
                                    <div style={{ display: 'flex', flexDirection: 'column', gap: '8px' }}>
                                        {recentProjects.map((project, i) => (
                                            <Card
                                                key={i}
                                                hoverable
                                                onClick={() => onOpenProject(project.path)}
                                                style={{ padding: '12px 16px' }}
                                            >
                                                <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
                                                    <div>
                                                        <div style={{ fontSize: '14px', fontWeight: 500 }}>
                                                            {project.name}
                                                        </div>
                                                        <div style={{ fontSize: '12px', color: theme.foregroundMuted, marginTop: '2px' }}>
                                                            {project.path}
                                                        </div>
                                                    </div>
                                                    {project.lastOpened && (
                                                        <span style={{ fontSize: '11px', color: theme.foregroundSubtle }}>
                                                            {project.lastOpened}
                                                        </span>
                                                    )}
                                                </div>
                                            </Card>
                                        ))}
                                    </div>
                                </div>
                            )}

                            {recentProjects.length === 0 && (
                                <Card style={{ textAlign: 'center', padding: '24px' }}>
                                    <CardDescription>
                                        No recent projects. Create a new project to get started.
                                    </CardDescription>
                                </Card>
                            )}
                        </>
                    ) : (
                        <>
                            <h1 style={{
                                fontSize: '24px',
                                fontWeight: 400,
                                marginBottom: '24px',
                                color: theme.foreground,
                            }}>
                                Create New Project
                            </h1>

                            <div style={{ display: 'flex', flexDirection: 'column', gap: '16px' }}>
                                <Input
                                    label="Project Name"
                                    placeholder="My Game"
                                    value={projectName}
                                    onChange={(e) => setProjectName(e.target.value)}
                                />
                                <Input
                                    label="Location"
                                    placeholder="/path/to/projects/my-game"
                                    value={projectPath}
                                    onChange={(e) => setProjectPath(e.target.value)}
                                />
                                <div style={{ display: 'flex', gap: '8px', marginTop: '8px' }}>
                                    <Button variant="default" onClick={handleCreate}>
                                        Create Project
                                    </Button>
                                    <Button variant="ghost" onClick={() => setShowNewProject(false)}>
                                        Cancel
                                    </Button>
                                </div>
                            </div>
                        </>
                    )}
                </div>
            </div>

            {/* Status bar */}
            <div style={{
                padding: '4px 12px',
                background: theme.statusBarBg,
                color: '#ffffff',
                fontSize: '11px',
                display: 'flex',
                justifyContent: 'space-between',
            }}>
                <span>Kepler Engine v0.1.0</span>
                <span>Ready</span>
            </div>
        </div>
    );
};
