#pragma once

#include <KeplerEngine/KeplerEngine_export.h>

#include <KeplerEngine/VulkanInstance.h>

namespace KeplerEngine
{
	class RenderingContext;

	class RenderingContextPrivate
	{
	public:
		explicit RenderingContextPrivate(RenderingContext* renderingCtx);

		VkFramebuffer framebuffer        = VK_NULL_HANDLE;
		VkRenderPass mainRenderPass      = VK_NULL_HANDLE;
		VkCommandBuffer primaryCmdBuffer = VK_NULL_HANDLE;
		VkExtent2D renderArea            = {0,0};

	private:
		RenderingContext* q				 = nullptr;
	};
}