#pragma once

#include "kepler/core/engine.hpp"
#include "kepler/ecs/world.hpp"
#include "kepler/render/rhi.hpp"
#include "kepler/render/vulkan_rhi.hpp"
#include "kepler/render/pipeline_registry.hpp"
#include "kepler/render/scene_renderer.hpp"

#include <chrono>
#include <filesystem>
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

    /// Path to a Kepler project directory (containing kepler.yaml).
    /// When empty, the player runs an empty placeholder scene.
    std::filesystem::path project_path;

    std::string moltenvk_path;   ///< Path to libMoltenVK.dylib on macOS; auto-detected if empty.
};

/// Standalone runtime: SDL3 window + engine + ECS world. Loads a Kepler
/// project from `<project_path>/.kepler/cooked/` and renders its scene
/// each frame.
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
    bool load_project_pipelines_and_scene();

    PlayerAppConfig config_;
    bool initialized_ = false;
    bool quit_requested_ = false;

    SDL_Window* window_ = nullptr;
    Engine engine_;
    std::unique_ptr<ecs::World> world_;
    std::unique_ptr<render::VulkanRHI> rhi_;
    render::PipelineRegistry pipeline_registry_;
    render::SceneRenderer scene_renderer_;
    bool vulkan_active_ = false;

    std::chrono::steady_clock::time_point last_tick_;
};

} // namespace kepler::player
