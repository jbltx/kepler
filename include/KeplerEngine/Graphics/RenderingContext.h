#pragma once

#include "../Gameplay/Components/CameraComponent.h"
#include "VulkanInstance.h"
#include "../Math/Extent2D.h"

namespace KeplerEngine
{
    class Window;
    class WindowPrivate;

    class KEPLER_ENGINE_EXPORT RenderingContext
    {
    public:
        void beginRenderPass(VkCommandBuffer cmdBuf, 
            VkRenderPassBeginInfo* info, VkSubpassContents subpassContent);
        VkFramebuffer currentFrameBuffer() const;
        VkCommandBuffer currentCommandBuffer() const;
        VkRenderPass defaultRenderPass() const;
        void endRenderPass(VkCommandBuffer cmdBuf);
        void submit();
        Extent2D swapChainImageSize() const;

    private:

        friend WindowPrivate;
    };
} // namespace KeplerEngine
