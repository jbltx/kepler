#pragma once

#include <KeplerEngine/KeplerEngine_export.h>

namespace KeplerEngine
{
    class KEPLER_ENGINE_EXPORT Application
    {
    private:
        bool m_isRunning;

        bool executeLoopStep();
        void initializeConfig();
        void initializeLogger();
        bool issueRenderingCommands();
        void parseArgs(int argc, char *argv[]);
        void shutdown(); 
        bool startup();
        bool update();
        void handleOSMessages();
        bool waitForLastPresentationAndGetTimestamp();
        bool waitForRenderThread();
    public:
        Application(int argc, char *argv[]);
        ~Application();

        int exec();
        const char* lastErrorMessage() const;
        void quit();
    };
    
}