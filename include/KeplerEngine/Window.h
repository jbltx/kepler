//
// Created by Mickael Bonfill on 2020-10-12.
//

#pragma once

#include "KeplerEngine_export.h"
#include "Extent2D.h"
#include "Vector2.h"

#include <vector>

namespace KeplerEngine
{
    class VulkanInstance;
    class VulkanRenderer;

    class KEPLER_ENGINE_EXPORT Window
    {
    public:

        enum WindowStatus
        {
            UNINITIALIZED,
            OUT_OF_DATE,
            READY
        };

        explicit Window(Window* parent = nullptr);
        ~Window();

        Extent2D drawableSize() const;
        void hide();
        bool isExposed() const;
        bool isFullScreen() const;
        Vector2 position() const;
        void setFullScreen(bool fullScreen);
        void setPosition(const Vector2 &position);
        void setSize(const Extent2D &size);
        void setTitle(const char* title);
        void setVulkanInstance(VulkanInstance *instance);
        void show();
        Extent2D size() const;
        const char* title() const;
        VulkanInstance *vulkanInstance() const;

    protected:
        void exposeEvent();
        void resizeEvent();

    private:
        VulkanRenderer* createRenderer();
        void init();
        void recreateSwapChain();
        void releaseSwapChain();
        void reset();

        bool m_isExposed;
        VulkanRenderer* m_renderer;        // owned
        WindowStatus m_status;
        void* m_surface;
        void* m_window;                    // owned (SDL_Window*)
        VulkanInstance * m_vulkanInstance; // not owned
    };
}

