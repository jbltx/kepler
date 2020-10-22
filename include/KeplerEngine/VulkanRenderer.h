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
        explicit VulkanRenderer(Window *window) noexcept;
        VulkanRenderer(const VulkanRenderer & s) = default;
        VulkanRenderer(VulkanRenderer && s) = default;
        VulkanRenderer& operator=(const VulkanRenderer & s) = default;
        VulkanRenderer& operator=(VulkanRenderer && s) = default;
        ~VulkanRenderer();

        void release() noexcept;

    private:
        Window *m_window;
    };
}


