//
// Created by Mickael Bonfill on 2020-10-12.
//

#pragma once

#include "KeplerEngine_export.h"

#include "VulkanInstance.h"

#include "Extent2D.h"
#include "Vector2.h"
#include <cstdint>

namespace KeplerEngine
{
    class VulkanInstance;
    class VulkanRenderer;
    class WindowPrivate;
    class IRenderPipeline;

    class KEPLER_ENGINE_EXPORT Window
    {
    public:
        explicit Window();
        Window(const Window & s) = default;
        Window(Window && s) = default;
        Window& operator=(const Window & s) = default;
        Window& operator=(Window && s) = default;
        ~Window();

        std::vector<VkPhysicalDeviceProperties> availablePhysicalDevices();
        Extent2D devicePixelRatio() const;
        Extent2D drawableSize() const noexcept;
        void frameReady();
        void handleEvent(void* sdlEvent) noexcept;
        void hide() noexcept;
        bool isFullScreen() const noexcept;
        bool isVisible() const noexcept;
        Vector2 position() const noexcept;
        void setFullScreen(bool fullScreen) noexcept;
        void setPosition(const Vector2 &position) noexcept;
        void setRenderer(IRenderPipeline* renderer);
        void setSize(const Extent2D &size) noexcept;
        void setTitle(const char* title) noexcept;
        void setVisible(bool visible) noexcept;
        void show() noexcept;
        std::vector<VkExtensionProperties> supportedDeviceExtensions();
        Extent2D size() const noexcept;
        const char* title() const noexcept;
        VulkanInstance *inst() const noexcept;
        uint32_t wId() const noexcept;

    protected:
        virtual VulkanRenderer* createRenderer();

    private:
        void close();

        WindowPrivate* d;
        friend class Application;
        friend VulkanInstance;
        friend WindowPrivate;
    };
}

