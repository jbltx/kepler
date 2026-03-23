#include <gtest/gtest.h>
#include "kepler/render/dx12_rhi.hpp"

using namespace kepler::render;
using namespace kepler;

TEST(DX12RHI, BackendType) {
    DX12RHI rhi;
    EXPECT_EQ(rhi.backend_type(), BackendType::DX12);
}

TEST(DX12RHI, BackendName) {
    DX12RHI rhi;
    EXPECT_EQ(rhi.backend_name(), "DirectX 12");
}

TEST(DX12RHI, NotInitializedByDefault) {
    DX12RHI rhi;
    EXPECT_FALSE(rhi.is_initialized());
}

TEST(DX12RHI, Initialize) {
    DX12RHI rhi;
    RHIConfig config;
    config.backend = BackendType::DX12;
    config.width = 1920;
    config.height = 1080;
    config.validation_layers = true;
    EXPECT_TRUE(rhi.initialize(config));
    EXPECT_TRUE(rhi.is_initialized());
    rhi.shutdown();
}

TEST(DX12RHI, DoubleInitializeReturnsFalse) {
    DX12RHI rhi;
    RHIConfig config;
    config.backend = BackendType::DX12;
    EXPECT_TRUE(rhi.initialize(config));
    EXPECT_FALSE(rhi.initialize(config));
    rhi.shutdown();
}

TEST(DX12RHI, Shutdown) {
    DX12RHI rhi;
    RHIConfig config;
    config.backend = BackendType::DX12;
    rhi.initialize(config);
    rhi.shutdown();
    EXPECT_FALSE(rhi.is_initialized());
}

TEST(DX12RHI, StubsReturnFalseBeforeInit) {
    DX12RHI rhi;
    EXPECT_FALSE(rhi.create_command_queue());
    EXPECT_FALSE(rhi.create_swap_chain(800, 600));
    EXPECT_FALSE(rhi.create_root_signature());
    EXPECT_FALSE(rhi.create_pipeline_state("test"));
    EXPECT_FALSE(rhi.create_descriptor_heap(16));
}

TEST(DX12RHI, StubsReturnTrueAfterInit) {
    DX12RHI rhi;
    RHIConfig config;
    config.backend = BackendType::DX12;
    rhi.initialize(config);

    EXPECT_TRUE(rhi.create_command_queue());
    EXPECT_TRUE(rhi.create_swap_chain(1920, 1080));
    EXPECT_TRUE(rhi.create_root_signature());
    EXPECT_TRUE(rhi.create_pipeline_state("test_pso"));
    EXPECT_TRUE(rhi.create_descriptor_heap(256));

    rhi.shutdown();
}

TEST(DX12RHI, VoidStubsDoNotCrash) {
    DX12RHI rhi;
    RHIConfig config;
    config.backend = BackendType::DX12;
    rhi.initialize(config);

    EXPECT_NO_THROW(rhi.execute_command_list());
    EXPECT_NO_THROW(rhi.present());
    EXPECT_NO_THROW(rhi.wait_for_gpu());

    rhi.shutdown();
}

TEST(DX12RHI, AdapterDescription) {
    DX12RHI rhi;
    EXPECT_FALSE(rhi.adapter_description().empty());
    EXPECT_NE(rhi.adapter_description().find("DX12"), std::string::npos);
}
