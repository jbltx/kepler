#include "kepler/render/scene_renderer.hpp"
#include "kepler/ecs/world.hpp"
#include "kepler/ecs/components.hpp"
#include "kepler/core/log.hpp"

#if defined(KEPLER_HAS_VULKAN)
#  include <volk.h>
#endif

namespace kepler::render {

#if defined(KEPLER_HAS_VULKAN)

int SceneRenderer::render(VulkanRHI& rhi, ecs::World& world,
                           const PipelineRegistry& registry) const {
    VkCommandBuffer cb = rhi.current_command_buffer();
    if (cb == VK_NULL_HANDLE) return 0;

    // Explicit query so flecs registers + iterates MeshComponent reliably
    // even though the component is registered in a different translation
    // unit (engine/scene/instantiate.cpp).
    auto& flecs_world = world.raw();
    auto query = flecs_world.query<ecs::MeshComponent>();

    int draws = 0;
    query.each([&](flecs::entity /*e*/, ecs::MeshComponent& mesh) {
        if (mesh.vertex_count == 0) return;
        auto handle = registry.get(mesh.pipeline_name);
        if (!handle) {
            Log::write(LogLevel::Warn, "SceneRenderer",
                       "no pipeline `" + mesh.pipeline_name + "` registered");
            return;
        }
        VkPipeline pipe = rhi.pipeline_for(*handle);
        if (pipe == VK_NULL_HANDLE) return;
        vkCmdBindPipeline(cb, VK_PIPELINE_BIND_POINT_GRAPHICS, pipe);
        vkCmdDraw(cb, mesh.vertex_count, 1, 0, 0);
        ++draws;
    });

    static int logged = 0;
    if (draws > 0 && logged < 1) {
        Log::write(LogLevel::Info, "SceneRenderer",
                   "first frame: " + std::to_string(draws) + " draws issued");
        ++logged;
    }
    return draws;
}

#else  // !KEPLER_HAS_VULKAN

int SceneRenderer::render(VulkanRHI&, ecs::World&, const PipelineRegistry&) const {
    return 0;
}

#endif

} // namespace kepler::render
