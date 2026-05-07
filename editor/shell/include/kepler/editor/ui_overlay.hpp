#pragma once

// UI overlay for the editor: composites the CEF-rendered React tree (received
// as a BGRA pixel buffer via KeplerRenderHandler::OnPaint) over the Vulkan
// scene each frame as a fullscreen alpha-blended quad.

#include "kepler/render/vulkan_rhi.hpp"

#include <cstdint>

#if defined(KEPLER_HAS_VULKAN)
#  include <volk.h>
#endif

namespace kepler::editor {

class UIOverlay {
public:
    UIOverlay() = default;
    ~UIOverlay();

    UIOverlay(const UIOverlay&) = delete;
    UIOverlay& operator=(const UIOverlay&) = delete;

    /// Create the texture (sized to swapchain extent), staging buffer,
    /// descriptor set, and pipeline. Must be called after VulkanRHI is
    /// fully initialized (device + render pass exist).
    bool initialize(render::VulkanRHI& rhi);

    /// Reallocate the texture + staging buffer at the current swapchain
    /// extent. Call after a window resize (which already rebuilt the
    /// swapchain inside VulkanRHI::resize).
    bool resize();

    /// Upload BGRA pixel data into the texture. Records the staging copy
    /// + image-layout barriers into `cb` BEFORE the render pass starts.
    /// Width/height must match the texture; if they don't (e.g., CEF hasn't
    /// caught up to a resize yet), the upload is skipped this frame.
    void upload(const std::uint8_t* bgra, int width, int height,
                VkCommandBuffer cb);

    /// Record the fullscreen quad draw INSIDE the render pass. Must be
    /// called after begin_render_pass and after the scene has rendered
    /// (so the UI composites on top).
    void draw(VkCommandBuffer cb, VkExtent2D extent);

    /// Release Vulkan resources. Safe to call multiple times.
    void shutdown();

private:
    bool create_texture(VkExtent2D extent);
    void destroy_texture();
    bool create_staging(VkDeviceSize size);
    void destroy_staging();
    bool create_descriptor_set();
    bool create_pipeline();
    [[nodiscard]] std::uint32_t find_memory_type(std::uint32_t type_bits,
                                                  VkMemoryPropertyFlags props) const;

    render::VulkanRHI* rhi_ = nullptr;
    VkExtent2D extent_{};

#if defined(KEPLER_HAS_VULKAN)
    // Texture
    VkImage         image_       = VK_NULL_HANDLE;
    VkDeviceMemory  image_mem_   = VK_NULL_HANDLE;
    VkImageView     image_view_  = VK_NULL_HANDLE;
    VkSampler       sampler_     = VK_NULL_HANDLE;
    VkImageLayout   image_layout_ = VK_IMAGE_LAYOUT_UNDEFINED;

    // Staging
    VkBuffer        staging_buf_ = VK_NULL_HANDLE;
    VkDeviceMemory  staging_mem_ = VK_NULL_HANDLE;
    void*           staging_map_ = nullptr;
    VkDeviceSize    staging_size_ = 0;

    // Descriptors + pipeline
    VkDescriptorSetLayout dset_layout_ = VK_NULL_HANDLE;
    VkDescriptorPool      dset_pool_   = VK_NULL_HANDLE;
    VkDescriptorSet       dset_        = VK_NULL_HANDLE;
    VkPipelineLayout      pipeline_layout_ = VK_NULL_HANDLE;
    VkPipeline            pipeline_        = VK_NULL_HANDLE;
#endif
};

} // namespace kepler::editor
