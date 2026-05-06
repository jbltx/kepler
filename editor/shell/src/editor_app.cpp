#include "kepler/editor/editor_app.hpp"
#include "kepler/core/log.hpp"

#if !defined(KEPLER_EDITOR_HEADLESS_ONLY)
#include <SDL3/SDL.h>
#endif

namespace kepler::editor {

EditorApp::EditorApp() = default;

EditorApp::~EditorApp() {
    if (initialized_) {
        shutdown();
    }
}

bool EditorApp::initialize(const EditorAppConfig& config) {
    if (initialized_) {
        Log::write(LogLevel::Warn, "EditorApp", "already initialized");
        return false;
    }

    config_ = config;

#if !defined(KEPLER_EDITOR_HEADLESS_ONLY)
    if (!config_.headless) {
        if (!SDL_Init(SDL_INIT_VIDEO | SDL_INIT_EVENTS)) {
            Log::write(LogLevel::Error, "EditorApp",
                       std::string("SDL_Init failed: ") + SDL_GetError());
            return false;
        }

        window_ = SDL_CreateWindow(
            config_.project_name.c_str(),
            config_.window_width, config_.window_height,
            SDL_WINDOW_RESIZABLE | SDL_WINDOW_HIGH_PIXEL_DENSITY);

        if (!window_) {
            Log::write(LogLevel::Error, "EditorApp",
                       std::string("SDL_CreateWindow failed: ") + SDL_GetError());
            SDL_Quit();
            return false;
        }
    }
#endif

    EngineConfig engine_config;
    engine_config.project_name = config_.project_name;
    engine_config.headless = config_.headless;

    if (!engine_.initialize(engine_config)) {
        Log::write(LogLevel::Error, "EditorApp", "engine initialize failed");
#if !defined(KEPLER_EDITOR_HEADLESS_ONLY)
        if (window_) { SDL_DestroyWindow(window_); window_ = nullptr; }
        if (!config_.headless) SDL_Quit();
#endif
        return false;
    }

    world_ = std::make_unique<ecs::World>();

    rhi_ = std::make_unique<render::NullRHI>();
    render::RHIConfig rhi_config;
    rhi_config.width = static_cast<u32>(config_.window_width);
    rhi_config.height = static_cast<u32>(config_.window_height);
    rhi_->initialize(rhi_config);

    if (!mcp_host_.initialize()) {
        Log::write(LogLevel::Warn, "EditorApp", "MCPHost initialize failed");
    }

    if (!config_.headless && CefLifecycle::has_cef()) {
        if (!cef_.initialize(config_.argc, config_.argv, config_.cef_resources_dir)) {
            Log::write(LogLevel::Warn, "EditorApp",
                       "CEF initialize failed; continuing without web panels");
        }
    }

    last_tick_ = std::chrono::steady_clock::now();
    initialized_ = true;

    Log::write(LogLevel::Info, "EditorApp",
               "initialized (" + config_.project_name + ", " +
               (config_.headless ? "headless" : "windowed") + ")");
    return true;
}

bool EditorApp::tick() {
    if (!initialized_) {
        return false;
    }

#if !defined(KEPLER_EDITOR_HEADLESS_ONLY)
    if (!config_.headless) {
        SDL_Event event;
        while (SDL_PollEvent(&event)) {
            if (event.type == SDL_EVENT_QUIT ||
                (event.type == SDL_EVENT_WINDOW_CLOSE_REQUESTED &&
                 (!window_ || event.window.windowID == SDL_GetWindowID(window_)))) {
                quit_requested_ = true;
            }
        }
    }
#endif

    auto now = std::chrono::steady_clock::now();
    float dt = std::chrono::duration<float>(now - last_tick_).count();
    last_tick_ = now;

    world_->tick(dt);

    if (cef_.is_initialized()) {
        cef_.do_message_loop_work();
    }

    return !quit_requested_;
}

void EditorApp::run() {
    while (tick()) {}
}

void EditorApp::request_quit() {
    quit_requested_ = true;
}

void EditorApp::shutdown() {
    if (!initialized_) {
        return;
    }

    if (cef_.is_initialized()) {
        cef_.shutdown();
    }
    mcp_host_.shutdown();

    if (rhi_) { rhi_->shutdown(); rhi_.reset(); }
    world_.reset();
    engine_.shutdown();

#if !defined(KEPLER_EDITOR_HEADLESS_ONLY)
    if (window_) {
        SDL_DestroyWindow(window_);
        window_ = nullptr;
    }
    if (!config_.headless) {
        SDL_Quit();
    }
#endif

    initialized_ = false;
    Log::write(LogLevel::Info, "EditorApp", "shutdown complete");
}

} // namespace kepler::editor
