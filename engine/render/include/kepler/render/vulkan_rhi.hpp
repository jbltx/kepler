#pragma once
#include "kepler/render/rhi.hpp"
#include "kepler/core/log.hpp"

#include <functional>
#include <memory>
#include <string>
#include <vector>

#if defined(KEPLER_HAS_VULKAN)
#  include <volk.h>
#endif

namespace kepler::render {

/// Parameters required to initialize a real Vulkan RHI. The host (editor or
/// player) supplies the per-platform glue:
///   - get_loader:       returns a PFN_vkGetInstanceProcAddr (typically from
///                       SDL_Vulkan_GetVkGetInstanceProcAddr after
///                       SDL_Vulkan_LoadLibrary). Used by volkInitializeCustom.
///   - required_extensions: instance extensions returned by SDL3
///                       (SDL_Vulkan_GetInstanceExtensions).
///   - create_surface:   given the instance, returns a VkSurfaceKHR (typically
///                       from SDL_Vulkan_CreateSurface).
struct VulkanInitParams {
    int width = 0;
    int height = 0;
    bool validation_layers = false;
    std::vector<const char*> required_extensions;
    std::function<void*()> get_loader;
#if defined(KEPLER_HAS_VULKAN)
    std::function<VkSurfaceKHR(VkInstance)> create_surface;
#endif

    /// Directory containing compiled SPIR-V (triangle.vert.spv etc.). Empty
    /// disables shader-dependent passes; the present loop still runs.
    std::string shaders_dir;
};

/// Vulkan render-hardware interface. When KEPLER_HAS_VULKAN is undefined the
/// implementation collapses to the legacy stub so engine/render still builds
/// in environments without MoltenVK/volk available.
class VulkanRHI final : public RHI {
public:
    VulkanRHI();
    ~VulkanRHI();

    VulkanRHI(const VulkanRHI&) = delete;
    VulkanRHI& operator=(const VulkanRHI&) = delete;

    // RHI interface (legacy stub-compatible):
    bool initialize(const RHIConfig& config) override;
    void shutdown() override;
    [[nodiscard]] BackendType backend_type() const override { return BackendType::Vulkan; }
    [[nodiscard]] std::string backend_name() const override { return "Vulkan"; }

    /// Real Vulkan init (host supplies surface + loader).
    bool initialize_vulkan(const VulkanInitParams& params);

    /// Per-frame loop. begin_frame acquires the next swap-chain image and
    /// records a clear render pass. end_frame submits. present queues for
    /// presentation. Returns false on swap-chain out-of-date so the host can
    /// recreate.
    bool begin_frame();
    void end_frame();
    bool present();

    /// Resize handling: rebuild swap chain + framebuffers at the new size.
    bool resize(int width, int height);

    void wait_idle();

    [[nodiscard]] bool is_initialized() const { return initialized_; }
    [[nodiscard]] std::string device_name() const;

private:
    bool initialized_ = false;
    RHIConfig config_;

    struct Impl;
    std::unique_ptr<Impl> impl_;

#if defined(KEPLER_HAS_VULKAN)
    bool create_swapchain();
    void destroy_swapchain();
    bool create_render_pass_and_framebuffers();
    void destroy_render_pass_and_framebuffers();
    bool create_triangle_pipeline(const std::string& shaders_dir);
    void destroy_triangle_pipeline();
#endif
};

} // namespace kepler::render
