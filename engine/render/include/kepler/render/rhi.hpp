#pragma once

#include "kepler/core/types.hpp"

#include <string>

namespace kepler::render {

/// Identifies the graphics backend in use.
enum class BackendType {
    None,
    Vulkan,
    DX12,
    AGC,   // PS5 (Apple Graphics Compute-derived Sony API)
    NVN2   // Nintendo Switch next-gen graphics API
};

/// Configuration for the RHI.
struct RHIConfig {
    BackendType backend = BackendType::None;
    bool validation_layers = false;
    u32 width = 1280;
    u32 height = 720;
};

/// Abstract Render Hardware Interface. Concrete backends (Vulkan, DX12, …)
/// will implement this interface.
class RHI {
public:
    virtual ~RHI() = default;

    virtual bool initialize(const RHIConfig& config) = 0;
    virtual void shutdown() = 0;

    [[nodiscard]] virtual BackendType backend_type() const = 0;
    [[nodiscard]] virtual std::string backend_name() const = 0;
};

/// A no-op backend used when running headless without any GPU.
class NullRHI final : public RHI {
public:
    bool initialize(const RHIConfig& config) override;
    void shutdown() override;

    [[nodiscard]] BackendType backend_type() const override { return BackendType::None; }
    [[nodiscard]] std::string backend_name() const override { return "Null"; }
};

} // namespace kepler::render
