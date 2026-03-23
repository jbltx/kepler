#include "kepler/core/engine.hpp"
#include "kepler/core/log.hpp"
#include "kepler/core/platform.hpp"

namespace kepler {

bool Engine::initialize(const EngineConfig& config) {
    if (initialized_) {
        Log::write(LogLevel::Warn, "Engine", "Already initialized");
        return false;
    }

    config_ = config;

    Log::write(LogLevel::Info, "Engine",
        std::string("Initializing Kepler Engine v0.1.0 on ") + platform_name());
    Log::write(LogLevel::Info, "Engine",
        std::string("Project: ") + config_.project_name);
    Log::write(LogLevel::Info, "Engine",
        std::string("Headless: ") + (config_.headless ? "true" : "false"));

    initialized_ = true;
    Log::write(LogLevel::Info, "Engine", "Initialization complete");
    return true;
}

void Engine::shutdown() {
    if (!initialized_) return;

    Log::write(LogLevel::Info, "Engine", "Shutting down");
    initialized_ = false;
}

} // namespace kepler
