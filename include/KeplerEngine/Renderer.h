//
// Created by Mickael Bonfill on 2020-10-12.
//

#pragma once

#include <KeplerEngine/KeplerEngine_export.h>

#include <volk.h>

namespace KeplerEngine
{
    class Window;

    class KEPLER_ENGINE_EXPORT Renderer
    {
    public:
        static VkInstance s_vkInstance;

        explicit Renderer(Window *window);
        ~Renderer();

    private:
        void createVulkanInstance();

        Window *m_window;
    };
}


