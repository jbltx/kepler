#pragma once

#include <KeplerEngine/KeplerEngine_export.h>
#include <KeplerEngine/Utils/NonCopyable.hpp>
#include <KeplerEngine/Graphics/VulkanInstance.h>
#include <KeplerEngine/Math/Extent2D.h>
#include <KeplerEngine/Math/Vector2.h>

#include <cstdint>
#include <vector>

namespace KeplerEngine
{
    class VulkanInstance;
    class VulkanRenderer;
    class WindowPrivate;
    class IRenderPipeline;

    class KEPLER_ENGINE_EXPORT Window : NonCopyable
    {
    public:
        explicit Window();
        ~Window();

        std::vector<VkPhysicalDeviceProperties> availablePhysicalDevices();
        Extent2D devicePixelRatio() const;
        Extent2D drawableSize() const noexcept;
        void handleEvent(void* sdlEvent) noexcept;
        void hide() noexcept;
        bool isFullScreen() const noexcept;
        bool isVisible() const noexcept;
        Vector2 position() const noexcept;
        void setFullScreen(bool fullScreen) noexcept;
        void setPosition(const Vector2 &position) noexcept;
        void switchToRenderPipeline(IRenderPipeline* renderPipeline);
        void setSize(const Extent2D &size) noexcept;
        void setTitle(const char* title) noexcept;
        void setVisible(bool visible) noexcept;
        void show() noexcept;
        std::vector<VkExtensionProperties> supportedDeviceExtensions();
        Extent2D size() const noexcept;
        const char* title() const noexcept;
        VulkanInstance *inst() const noexcept;
        uint32_t wId() const noexcept;

    private:
        void close();

        WindowPrivate* d;

        friend class Application;
        friend VulkanInstance;
        friend WindowPrivate;
    };
}

