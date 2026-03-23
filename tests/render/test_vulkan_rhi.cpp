#include <gtest/gtest.h>
#include "kepler/render/vulkan_rhi.hpp"

using namespace kepler::render;
using namespace kepler;

TEST(VulkanRHI, BackendType) {
    VulkanRHI rhi;
    EXPECT_EQ(rhi.backend_type(), BackendType::Vulkan);
}

TEST(VulkanRHI, BackendName) {
    VulkanRHI rhi;
    EXPECT_EQ(rhi.backend_name(), "Vulkan");
}

TEST(VulkanRHI, NotInitializedByDefault) {
    VulkanRHI rhi;
    EXPECT_FALSE(rhi.is_initialized());
}

TEST(VulkanRHI, Initialize) {
    VulkanRHI rhi;
    RHIConfig config;
    config.backend = BackendType::Vulkan;
    config.width = 1920;
    config.height = 1080;
    config.validation_layers = true;
    EXPECT_TRUE(rhi.initialize(config));
    EXPECT_TRUE(rhi.is_initialized());
    rhi.shutdown();
}

TEST(VulkanRHI, DoubleInitializeReturnsFalse) {
    VulkanRHI rhi;
    RHIConfig config;
    config.backend = BackendType::Vulkan;
    EXPECT_TRUE(rhi.initialize(config));
    EXPECT_FALSE(rhi.initialize(config));
    rhi.shutdown();
}

TEST(VulkanRHI, Shutdown) {
    VulkanRHI rhi;
    RHIConfig config;
    config.backend = BackendType::Vulkan;
    rhi.initialize(config);
    rhi.shutdown();
    EXPECT_FALSE(rhi.is_initialized());
}

TEST(VulkanRHI, StubsReturnFalseBeforeInit) {
    VulkanRHI rhi;
    EXPECT_FALSE(rhi.create_instance());
    EXPECT_FALSE(rhi.create_surface(nullptr));
    EXPECT_FALSE(rhi.create_logical_device());
    EXPECT_FALSE(rhi.create_swap_chain(800, 600));
    EXPECT_FALSE(rhi.create_render_pass());
    EXPECT_FALSE(rhi.create_graphics_pipeline("test"));
    EXPECT_FALSE(rhi.create_framebuffers());
    EXPECT_FALSE(rhi.create_command_pool());
    EXPECT_FALSE(rhi.begin_frame());
}

TEST(VulkanRHI, StubsReturnTrueAfterInit) {
    VulkanRHI rhi;
    RHIConfig config;
    config.backend = BackendType::Vulkan;
    rhi.initialize(config);

    EXPECT_TRUE(rhi.create_instance());
    EXPECT_TRUE(rhi.create_surface(nullptr));
    EXPECT_TRUE(rhi.create_logical_device());
    EXPECT_TRUE(rhi.create_swap_chain(1920, 1080));
    EXPECT_TRUE(rhi.create_render_pass());
    EXPECT_TRUE(rhi.create_graphics_pipeline("test_pipeline"));
    EXPECT_TRUE(rhi.create_framebuffers());
    EXPECT_TRUE(rhi.create_command_pool());
    EXPECT_TRUE(rhi.begin_frame());

    rhi.shutdown();
}

TEST(VulkanRHI, VoidStubsDoNotCrash) {
    VulkanRHI rhi;
    RHIConfig config;
    config.backend = BackendType::Vulkan;
    rhi.initialize(config);

    EXPECT_NO_THROW(rhi.end_frame());
    EXPECT_NO_THROW(rhi.present());
    EXPECT_NO_THROW(rhi.wait_idle());

    rhi.shutdown();
}

TEST(VulkanRHI, DeviceName) {
    VulkanRHI rhi;
    EXPECT_FALSE(rhi.device_name().empty());
    EXPECT_NE(rhi.device_name().find("Vulkan"), std::string::npos);
}
