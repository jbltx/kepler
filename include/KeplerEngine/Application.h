#pragma once

#include <KeplerEngine/KeplerEngine_export.h>

#include <cstdint>
#include <vector>

namespace KeplerEngine
{
    class VulkanInstance;
    class Window;

    class KEPLER_ENGINE_EXPORT Application
    {
    public:
        Application(int argc, char *argv[]);
        ~Application();

        int exec();
        static Application *instance();
        const char* name() const;
        void quit();
        uint32_t version() const;
        VulkanInstance* vulkanInstance() const;

        static std::vector<Window*> windowList;

    private:
        static Application *s_instance;
        bool m_isRunning;
        VulkanInstance* m_vulkanInstance;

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
    };
}

#define kApp KeplerEngine::Application::instance