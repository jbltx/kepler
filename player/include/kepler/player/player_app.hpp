#pragma once

#include "kepler/core/engine.hpp"
#include "kepler/ecs/world.hpp"
#include "kepler/render/rhi.hpp"
#include "kepler/render/vulkan_rhi.hpp"

#include <chrono>
#include <memory>
#include <string>

struct SDL_Window;

namespace kepler::player {

/// Configuration for the standalone runtime player.
struct PlayerAppConfig {
    std::string project_name = "Kepler Player";
    int window_width = 1600;
    int window_height = 900;
    bool headless = false;       ///< No SDL window; used by tests.
    std::string scene_path;      ///< Optional cooked-scene path (Phase 5+).
    std::string moltenvk_path;   ///< Path to libMoltenVK.dylib on macOS; auto-detected if empty.
    std::string shaders_dir;     ///< Compiled SPIR-V directory; auto-detected if empty.
};

/// Standalone runtime: SDL3 window + engine + ECS world. No editor, no CEF,
/// no MCP. Loads a cooked scene and ticks the simulation until quit.
class PlayerApp {
public:
    PlayerApp();
    ~PlayerApp();

    PlayerApp(const PlayerApp&) = delete;
    PlayerApp& operator=(const PlayerApp&) = delete;

    bool initialize(const PlayerAppConfig& config);
    bool tick();
    void run();
    void request_quit();
    void shutdown();

    [[nodiscard]] bool is_initialized() const { return initialized_; }
    [[nodiscard]] SDL_Window* window() const { return window_; }
    [[nodiscard]] ecs::World* world() const { return world_.get(); }

private:
    PlayerAppConfig config_;
    bool initialized_ = false;
    bool quit_requested_ = false;

    SDL_Window* window_ = nullptr;
    Engine engine_;
    std::unique_ptr<ecs::World> world_;
    std::unique_ptr<render::VulkanRHI> rhi_;
    bool vulkan_active_ = false;

    std::chrono::steady_clock::time_point last_tick_;
};

} // namespace kepler::player
