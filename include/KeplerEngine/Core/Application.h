#pragma once

#include "../Utils/NonCopyable.hpp"
#include "Settings.h"
#include "../Graphics/Window.h"

#include <cstdint>
#include <vector>
#include <string>

namespace KeplerEngine
{
    class IGameManager;
    class IRenderPipeline;
    class VulkanInstance;

    class KEPLER_ENGINE_EXPORT Application : public NonCopyable
    {
    public:
        Application(int argc, char **argv);
        ~Application();

        std::string applicationDirectory() const;
        template<class T> inline int exec();
        static Application *instance() noexcept;
        const char* name() const noexcept;
        void quit() noexcept;
        std::string resourcesDirectory() const;
        uint32_t version() const noexcept;
        VulkanInstance* inst() const noexcept;

        static std::vector<Window*> s_windows;

    private:
        int execInternal();
        void executeLoopStep(Window *window);
        void initializeConfig() noexcept;
        void parseArgs(int argc, char **argv) noexcept;
        void shutdown(); 
        bool startup();
        void handleOSMessages();

        static Application* s_pInstance;
        
        std::string m_appDir;
        bool m_bIsRunning;
        Window* m_pMainWindow;
        IGameManager* m_pGameManager;
        VulkanInstance* m_pVulkanInstance;
        std::string m_resDir;
        Settings m_settings;
    };
}

#define kApp KeplerEngine::Application::instance()

#include "Application.impl.h"
