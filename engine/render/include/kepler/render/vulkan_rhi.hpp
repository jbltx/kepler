#pragma once
#include "kepler/render/rhi.hpp"
#include "kepler/render/pipeline.hpp"
#include "kepler/core/log.hpp"

#include <cstdint>
#include <functional>
#include <memory>
#include <optional>
#include <string>
#include <vector>

#if defined(KEPLER_HAS_VULKAN)
#  include <volk.h>
#endif

namespace kepler::render {

/// Opaque handle into the RHI's pipeline registry. 0 == invalid.
using PipelineHandle = uint32_t;
constexpr PipelineHandle kInvalidPipelineHandle = 0;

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

    /// Build a graphics pipeline from a project-supplied PipelineDesc.
    /// The desc's ShaderModules carry their SPIR-V bytecode + entry-point
    /// names; the RHI owns the resulting VkPipeline + VkPipelineLayout.
    /// Returns kInvalidPipelineHandle on failure.
    PipelineHandle create_pipeline(const PipelineDesc& desc);

    /// Destroy a previously-created pipeline. Safe to call with kInvalidPipelineHandle.
    void destroy_pipeline(PipelineHandle handle);

    /// Per-frame loop. begin_frame acquires the next swap-chain image and
    /// opens a clear render pass; the host then records draws against
    /// current_command_buffer(); end_frame submits; present queues.
    /// Returns false on out-of-date swap chain so the host can resize().
    bool begin_frame();

    /// Two-stage variant of begin_frame for hosts that need to record
    /// pre-renderpass commands (e.g. texture uploads via vkCmdCopyBufferToImage,
    /// which can't run inside a render pass). Use:
    ///   if (rhi.begin_frame_acquire()) {
    ///       // record uploads / barriers using current_command_buffer()
    ///       rhi.begin_render_pass();
    ///       // record draws
    ///       rhi.end_frame(); rhi.present();
    ///   }
    /// `begin_frame()` is equivalent to acquire + begin_render_pass.
    bool begin_frame_acquire();
    void begin_render_pass();

    void end_frame();
    bool present();

    /// Command buffer + extent for the in-progress frame; valid only between
    /// begin_frame returning true and end_frame.
#if defined(KEPLER_HAS_VULKAN)
    [[nodiscard]] VkCommandBuffer current_command_buffer() const;
    [[nodiscard]] VkExtent2D     current_extent() const;
    [[nodiscard]] VkPipeline     pipeline_for(PipelineHandle) const;
    [[nodiscard]] VkPipelineLayout pipeline_layout_for(PipelineHandle) const;

    // Accessors for clients that need to allocate their own Vulkan resources
    // (textures, samplers, descriptor sets) compatible with the swapchain
    // render pass. Used by the editor's UI overlay; player doesn't need them.
    [[nodiscard]] VkDevice         device() const;
    [[nodiscard]] VkPhysicalDevice physical_device() const;
    [[nodiscard]] VkQueue          graphics_queue() const;
    [[nodiscard]] uint32_t         graphics_queue_family() const;
    [[nodiscard]] VkRenderPass     render_pass() const;
    [[nodiscard]] VkFormat         swapchain_format() const;
#endif

    /// Resize handling: rebuild swap chain + framebuffers at the new size.
    bool resize(int width, int height);

    /// Restrict viewport+scissor to a fractional region of the swap-chain
    /// extent. Set to nullopt (default) to draw to the full swapchain — used
    /// by the player. The editor publishes the viewport panel rect via the JS
    /// bridge so Vulkan only renders inside the panel, not under the web UI.
    /// Coordinates are [0,1] fractions; (0,0) is top-left.
    struct ViewportRect { float x = 0.0f, y = 0.0f, w = 1.0f, h = 1.0f; };
    void set_viewport_rect(std::optional<ViewportRect> rect);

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
#endif
};

} // namespace kepler::render
