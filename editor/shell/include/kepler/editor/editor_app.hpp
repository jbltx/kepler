#pragma once

#include "kepler/core/engine.hpp"
#include "kepler/ecs/world.hpp"
#include "kepler/render/rhi.hpp"

#include <chrono>
#include <memory>
#include <string>

struct SDL_Window;

namespace kepler::editor {

/// Configuration for the editor shell.
struct EditorAppConfig {
    std::string project_name = "Kepler Editor";
    int window_width = 1600;
    int window_height = 900;
    bool headless = false;  ///< When true, no SDL window is created (used by tests).
};

/// Top-level editor application: owns the engine + window lifetime.
///
/// In Phase 1 this is just SDL + engine ticking; CEF integration arrives
/// in Phase 2. Headless mode allows constructing the app inside unit tests
/// without opening a real window.
class EditorApp {
public:
    EditorApp();
    ~EditorApp();

    EditorApp(const EditorApp&) = delete;
    EditorApp& operator=(const EditorApp&) = delete;

    /// Initialize SDL (unless headless), engine, ECS world, and RHI.
    bool initialize(const EditorAppConfig& config);

    /// Tick the engine once; returns false when the app has been asked to quit.
    bool tick();

    /// Run the main loop until quit is requested.
    void run();

    /// Request a graceful exit from the next tick.
    void request_quit();

    /// Tear down all subsystems.
    void shutdown();

    [[nodiscard]] bool is_initialized() const { return initialized_; }
    [[nodiscard]] SDL_Window* window() const { return window_; }

private:
    EditorAppConfig config_;
    bool initialized_ = false;
    bool quit_requested_ = false;

    SDL_Window* window_ = nullptr;
    Engine engine_;
    std::unique_ptr<ecs::World> world_;
    std::unique_ptr<render::RHI> rhi_;

    std::chrono::steady_clock::time_point last_tick_;
};

} // namespace kepler::editor
