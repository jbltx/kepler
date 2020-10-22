//
// Created by Mickael Bonfill on 2020-10-12.
//

#pragma once

#include "KeplerEngine_export.h"

namespace KeplerEngine
{
    class Window;

    class KEPLER_ENGINE_EXPORT VulkanRenderer
    {
    public:
        explicit VulkanRenderer(Window *window);
        ~VulkanRenderer();

        void release();

    private:
        Window *m_window;
    };
}


