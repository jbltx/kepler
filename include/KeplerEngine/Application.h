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
        Application(int argc, char **argv);
        Application(const Application& s) = default;
        Application(Application&& s) = default;
        Application& operator=(const Application& s) = default;
        Application& operator=(Application && s) = default;
        ~Application();

        int exec();
        static Application *instance() noexcept;
        const char* name() const noexcept;
        void quit() noexcept;
        uint32_t version() const noexcept;
        VulkanInstance* vulkanInstance() const noexcept;

        static std::vector<Window*> windowList;

    private:
        static Application *s_instance;
        bool m_isRunning;
        VulkanInstance* m_vulkanInstance;

        bool executeLoopStep();
        void initializeConfig() noexcept;
        bool issueRenderingCommands() noexcept;
        void parseArgs(int argc, char **argv) noexcept;
        void shutdown(); 
        bool startup();
        bool update() noexcept;
        void handleOSMessages();
        bool waitForLastPresentationAndGetTimestamp() noexcept;
        bool waitForRenderThread() noexcept;
    };
}

#define kApp KeplerEngine::Application::instance