#pragma once

#include <KeplerEngine/KeplerEngine_export.h>
#include <KeplerEngine/IGameManager.h>

#include <cstdint>
#include <vector>

namespace KeplerEngine
{
    class IRenderPipeline;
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
        void setGameManager(IGameManager *pGameManager);
        uint32_t version() const noexcept;
        VulkanInstance* inst() const noexcept;

        static std::vector<Window*> s_windows;

    private:
        void executeLoopStep(Window *window);
        void initializeConfig() noexcept;
        bool issueRenderingCommands() noexcept;
        void parseArgs(int argc, char **argv) noexcept;
        void shutdown(); 
        bool startup();
        bool update() noexcept;
        void handleOSMessages();
        bool waitForLastPresentationAndGetTimestamp() noexcept;
        bool waitForRenderThread() noexcept;

        static Application* s_pInstance;
        bool m_bIsRunning;
        Window* m_pMainWindow;
        IGameManager* m_pGameManager;
        IRenderPipeline* m_pRenderPipeline;
        VulkanInstance* m_pVulkanInstance;
    };
}

#define kApp KeplerEngine::Application::instance()
