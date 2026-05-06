#pragma once

#include "kepler/render/vulkan_rhi.hpp"
#include "kepler/render/pipeline_registry.hpp"

namespace kepler::ecs { class World; }

namespace kepler::render {

/// Walks the ECS world for entities with a MeshComponent and submits a
/// vkCmdBindPipeline + vkCmdDraw for each, looking pipelines up by name in
/// the registry. Must be called between rhi.begin_frame() and rhi.end_frame()
/// — uses rhi.current_command_buffer() under the hood.
class SceneRenderer {
public:
    /// Returns the number of draws issued (useful for tests / logging).
    int render(VulkanRHI& rhi, ecs::World& world, const PipelineRegistry& registry) const;
};

} // namespace kepler::render
