#include <gtest/gtest.h>
#include "kepler/render/vulkan_rhi.hpp"

using namespace kepler::render;
using namespace kepler;

// These tests cover the RHI-interface contract VulkanRHI must satisfy
// regardless of whether the build was compiled with KEPLER_HAS_VULKAN.
// Real Vulkan device bring-up requires a window surface and is exercised
// at runtime by the editor / player binaries.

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

TEST(VulkanRHI, MinimalInitialize) {
    VulkanRHI rhi;
    RHIConfig config;
    config.backend = BackendType::Vulkan;
    config.width = 1920;
    config.height = 1080;
    EXPECT_TRUE(rhi.initialize(config));
    EXPECT_TRUE(rhi.is_initialized());
    rhi.shutdown();
    EXPECT_FALSE(rhi.is_initialized());
}

TEST(VulkanRHI, DoubleInitializeReturnsFalse) {
    VulkanRHI rhi;
    RHIConfig config;
    config.backend = BackendType::Vulkan;
    EXPECT_TRUE(rhi.initialize(config));
    EXPECT_FALSE(rhi.initialize(config));
    rhi.shutdown();
}

TEST(VulkanRHI, FrameAndWaitIdleAreSafeBeforeDevice) {
    VulkanRHI rhi;
    RHIConfig config;
    config.backend = BackendType::Vulkan;
    rhi.initialize(config);

    // Without an initialize_vulkan call the device isn't up — these must be
    // safe no-ops, not crashes.
    EXPECT_FALSE(rhi.begin_frame());
    EXPECT_NO_THROW(rhi.end_frame());
    EXPECT_FALSE(rhi.present());
    EXPECT_NO_THROW(rhi.wait_idle());

    rhi.shutdown();
}

TEST(VulkanRHI, DeviceNameNonEmpty) {
    VulkanRHI rhi;
    EXPECT_FALSE(rhi.device_name().empty());
    EXPECT_NE(rhi.device_name().find("Vulkan"), std::string::npos);
}
