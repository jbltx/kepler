#pragma once

#include <string>

namespace kepler {

/// Top-level engine configuration passed at startup.
struct EngineConfig {
    std::string project_name = "Untitled";
    bool headless = true;
};

/// Core engine lifecycle manager.
class Engine {
public:
    /// Initialize all subsystems.
    bool initialize(const EngineConfig& config);

    /// Shut down all subsystems in reverse order.
    void shutdown();

    [[nodiscard]] bool is_initialized() const { return initialized_; }
    [[nodiscard]] const EngineConfig& config() const { return config_; }

private:
    EngineConfig config_;
    bool initialized_ = false;
};

} // namespace kepler
