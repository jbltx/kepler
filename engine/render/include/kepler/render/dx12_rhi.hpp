#pragma once
#include "kepler/render/rhi.hpp"
#include "kepler/core/log.hpp"

namespace kepler::render {

/// DX12 RHI stub — provides the interface structure for a future
/// DirectX 12 implementation. All methods are no-ops that log their calls.
/// Actual D3D12 API calls will be implemented when targeting Windows.
class DX12RHI final : public RHI {
public:
    bool initialize(const RHIConfig& config) override;
    void shutdown() override;

    [[nodiscard]] BackendType backend_type() const override { return BackendType::DX12; }
    [[nodiscard]] std::string backend_name() const override { return "DirectX 12"; }

    // DX12-specific stubs

    /// Create a command queue (stub).
    bool create_command_queue();

    /// Create a swap chain (stub).
    bool create_swap_chain(u32 width, u32 height);

    /// Create a root signature (stub).
    bool create_root_signature();

    /// Create a pipeline state object (stub).
    bool create_pipeline_state(const std::string& name);

    /// Create a descriptor heap (stub).
    bool create_descriptor_heap(u32 num_descriptors);

    /// Execute a command list (stub).
    void execute_command_list();

    /// Present the current frame (stub).
    void present();

    /// Wait for GPU to finish (stub).
    void wait_for_gpu();

    /// Get adapter description (stub).
    std::string adapter_description() const;

    bool is_initialized() const { return initialized_; }

private:
    bool initialized_ = false;
    RHIConfig config_;
};

} // namespace kepler::render
