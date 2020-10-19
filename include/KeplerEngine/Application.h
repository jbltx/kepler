#pragma once

#include <KeplerEngine/KeplerEngine_export.h>
#include "Window.h"

namespace KeplerEngine
{
    class KEPLER_ENGINE_EXPORT Application
    {
    private:
        static Application *s_instance;
        bool m_isRunning;
        Window* m_window;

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
        static Application *instance();
        const char* lastErrorMessage() const;
        const char* name() const;
        void quit();
        uint32_t version() const;
    };
    
}