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
        explicit Window(Window* parent = nullptr);
        ~Window();

        Extent2D drawableSize() const;
        bool isFullScreen() const;
        Vector2 position() const;
        void setFullScreen(bool fullScreen);
        void setPosition(const Vector2 &position);
        void setSize(const Extent2D &size);
        void setTitle(const char* title);
        Extent2D size() const;
        const char* title() const;
        VulkanInstance *vulkanInstance() const;

    private:
        VulkanRenderer* createRenderer();

        VulkanRenderer* m_renderer;        // owned
        void* m_window;                    // owned (SDL_Window*)
        VulkanInstance * m_vulkanInstance; // not owned

        friend class VulkanInstance;
    };
}

