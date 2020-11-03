#pragma once

#include <KeplerEngine/KeplerEngine_export.h>

#include <KeplerEngine/VulkanInstance.h>

namespace KeplerEngine
{
	class RenderPipeline;

	class KEPLER_ENGINE_EXPORT RenderPipelinePrivate
	{
		RenderPipeline* q = nullptr; // not owned
	public:
		explicit RenderPipelinePrivate(RenderPipeline* renderPipeline);

		VkShaderModule createShaderModule(const std::vector<char>& code);
	};
}