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

		VkCommandBuffer primaryCmdBuffer = VK_NULL_HANDLE;

	private:
		RenderingContext* q = nullptr;
	};
}