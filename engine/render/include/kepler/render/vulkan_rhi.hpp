#pragma once
#include "kepler/render/rhi.hpp"
#include "kepler/core/log.hpp"

namespace kepler::render {

/// Vulkan RHI stub — provides the interface structure for a future
/// Vulkan implementation. All methods are no-ops that log their calls.
/// Actual Vulkan API calls will be implemented when the Vulkan SDK is available.
class VulkanRHI final : public RHI {
public:
    bool initialize(const RHIConfig& config) override;
    void shutdown() override;

    [[nodiscard]] BackendType backend_type() const override { return BackendType::Vulkan; }
    [[nodiscard]] std::string backend_name() const override { return "Vulkan"; }

    // Vulkan-specific stubs

    /// Create a Vulkan instance (stub).
    bool create_instance();

    /// Create a window surface (stub).
    bool create_surface(void* native_window_handle);

    /// Select a physical device and create a logical device (stub).
    bool create_logical_device();

    /// Create a swap chain (stub).
    bool create_swap_chain(u32 width, u32 height);

    /// Create a render pass (stub).
    bool create_render_pass();

    /// Create a graphics pipeline (stub).
    bool create_graphics_pipeline(const std::string& name);

    /// Create framebuffers (stub).
    bool create_framebuffers();

    /// Create a command pool (stub).
    bool create_command_pool();

    /// Begin a new frame (stub).
    bool begin_frame();

    /// End the current frame (stub).
    void end_frame();

    /// Present the current frame (stub).
    void present();

    /// Wait for the device to be idle (stub).
    void wait_idle();

    /// Get the physical device name (stub).
    std::string device_name() const;

    bool is_initialized() const { return initialized_; }

private:
    bool initialized_ = false;
    RHIConfig config_;
};

} // namespace kepler::render
