#include "kepler/render/dx12_rhi.hpp"

namespace kepler::render {

bool DX12RHI::initialize(const RHIConfig& config) {
    if (initialized_) return false;
    config_ = config;
    Log::write(LogLevel::Info, "DX12RHI", "DX12 RHI stub initialized (no GPU operations)");
    Log::write(LogLevel::Info, "DX12RHI",
        "Configured: " + std::to_string(config.width) + "x" + std::to_string(config.height) +
        " validation=" + (config.validation_layers ? "on" : "off"));
    initialized_ = true;
    return true;
}

void DX12RHI::shutdown() {
    if (!initialized_) return;
    Log::write(LogLevel::Info, "DX12RHI", "DX12 RHI stub shut down");
    initialized_ = false;
}

bool DX12RHI::create_command_queue() {
    Log::write(LogLevel::Debug, "DX12RHI", "create_command_queue (stub)");
    return initialized_;
}

bool DX12RHI::create_swap_chain(u32 width, u32 height) {
    Log::write(LogLevel::Debug, "DX12RHI",
        "create_swap_chain " + std::to_string(width) + "x" + std::to_string(height) + " (stub)");
    return initialized_;
}

bool DX12RHI::create_root_signature() {
    Log::write(LogLevel::Debug, "DX12RHI", "create_root_signature (stub)");
    return initialized_;
}

bool DX12RHI::create_pipeline_state(const std::string& name) {
    Log::write(LogLevel::Debug, "DX12RHI", "create_pipeline_state '" + name + "' (stub)");
    return initialized_;
}

bool DX12RHI::create_descriptor_heap(u32 num_descriptors) {
    Log::write(LogLevel::Debug, "DX12RHI",
        "create_descriptor_heap (" + std::to_string(num_descriptors) + " descriptors) (stub)");
    return initialized_;
}

void DX12RHI::execute_command_list() {
    Log::write(LogLevel::Debug, "DX12RHI", "execute_command_list (stub)");
}

void DX12RHI::present() {
    Log::write(LogLevel::Debug, "DX12RHI", "present (stub)");
}

void DX12RHI::wait_for_gpu() {
    Log::write(LogLevel::Debug, "DX12RHI", "wait_for_gpu (stub)");
}

std::string DX12RHI::adapter_description() const {
    return "DX12 Stub Adapter (no GPU)";
}

} // namespace kepler::render
