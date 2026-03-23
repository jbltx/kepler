#include "kepler/render/vulkan_rhi.hpp"

namespace kepler::render {

bool VulkanRHI::initialize(const RHIConfig& config) {
    if (initialized_) return false;
    config_ = config;
    Log::write(LogLevel::Info, "VulkanRHI", "Vulkan RHI stub initialized (no GPU operations)");
    Log::write(LogLevel::Info, "VulkanRHI",
        "Configured: " + std::to_string(config.width) + "x" + std::to_string(config.height) +
        " validation=" + (config.validation_layers ? "on" : "off"));
    initialized_ = true;
    return true;
}

void VulkanRHI::shutdown() {
    if (!initialized_) return;
    Log::write(LogLevel::Info, "VulkanRHI", "Vulkan RHI stub shut down");
    initialized_ = false;
}

bool VulkanRHI::create_instance() {
    Log::write(LogLevel::Debug, "VulkanRHI", "create_instance (stub)");
    return initialized_;
}

bool VulkanRHI::create_surface(void* /*native_window_handle*/) {
    Log::write(LogLevel::Debug, "VulkanRHI", "create_surface (stub)");
    return initialized_;
}

bool VulkanRHI::create_logical_device() {
    Log::write(LogLevel::Debug, "VulkanRHI", "create_logical_device (stub)");
    return initialized_;
}

bool VulkanRHI::create_swap_chain(u32 width, u32 height) {
    Log::write(LogLevel::Debug, "VulkanRHI",
        "create_swap_chain " + std::to_string(width) + "x" + std::to_string(height) + " (stub)");
    return initialized_;
}

bool VulkanRHI::create_render_pass() {
    Log::write(LogLevel::Debug, "VulkanRHI", "create_render_pass (stub)");
    return initialized_;
}

bool VulkanRHI::create_graphics_pipeline(const std::string& name) {
    Log::write(LogLevel::Debug, "VulkanRHI", "create_graphics_pipeline '" + name + "' (stub)");
    return initialized_;
}

bool VulkanRHI::create_framebuffers() {
    Log::write(LogLevel::Debug, "VulkanRHI", "create_framebuffers (stub)");
    return initialized_;
}

bool VulkanRHI::create_command_pool() {
    Log::write(LogLevel::Debug, "VulkanRHI", "create_command_pool (stub)");
    return initialized_;
}

bool VulkanRHI::begin_frame() {
    Log::write(LogLevel::Debug, "VulkanRHI", "begin_frame (stub)");
    return initialized_;
}

void VulkanRHI::end_frame() {
    Log::write(LogLevel::Debug, "VulkanRHI", "end_frame (stub)");
}

void VulkanRHI::present() {
    Log::write(LogLevel::Debug, "VulkanRHI", "present (stub)");
}

void VulkanRHI::wait_idle() {
    Log::write(LogLevel::Debug, "VulkanRHI", "wait_idle (stub)");
}

std::string VulkanRHI::device_name() const {
    return "Vulkan Stub Device (no GPU)";
}

} // namespace kepler::render
