#include "kepler/player/player_app.hpp"
#include "kepler/core/log.hpp"
#include "kepler/core/math.hpp"

#if !defined(KEPLER_PLAYER_HEADLESS_ONLY)
#include <SDL3/SDL.h>
#endif

namespace kepler::player {

PlayerApp::PlayerApp() = default;

PlayerApp::~PlayerApp() {
    if (initialized_) {
        shutdown();
    }
}

bool PlayerApp::initialize(const PlayerAppConfig& config) {
    if (initialized_) return false;
    config_ = config;

#if !defined(KEPLER_PLAYER_HEADLESS_ONLY)
    if (!config_.headless) {
        if (!SDL_Init(SDL_INIT_VIDEO | SDL_INIT_EVENTS)) {
            Log::write(LogLevel::Error, "PlayerApp",
                       std::string("SDL_Init failed: ") + SDL_GetError());
            return false;
        }
        window_ = SDL_CreateWindow(
            config_.project_name.c_str(),
            config_.window_width, config_.window_height,
            SDL_WINDOW_RESIZABLE | SDL_WINDOW_HIGH_PIXEL_DENSITY);
        if (!window_) {
            Log::write(LogLevel::Error, "PlayerApp",
                       std::string("SDL_CreateWindow failed: ") + SDL_GetError());
            SDL_Quit();
            return false;
        }
    }
#endif

    EngineConfig engine_cfg;
    engine_cfg.project_name = config_.project_name;
    engine_cfg.headless = config_.headless;
    if (!engine_.initialize(engine_cfg)) {
        Log::write(LogLevel::Error, "PlayerApp", "engine initialize failed");
#if !defined(KEPLER_PLAYER_HEADLESS_ONLY)
        if (window_) { SDL_DestroyWindow(window_); window_ = nullptr; }
        if (!config_.headless) SDL_Quit();
#endif
        return false;
    }

    world_ = std::make_unique<ecs::World>();

    rhi_ = std::make_unique<render::NullRHI>();
    render::RHIConfig rhi_cfg;
    rhi_cfg.width = static_cast<u32>(config_.window_width);
    rhi_cfg.height = static_cast<u32>(config_.window_height);
    rhi_->initialize(rhi_cfg);

    // Hardcoded placeholder scene: one named entity with a transform. A
    // future cook step will load `config_.scene_path` instead.
    Transform t;
    world_->create_entity("PlayerSpawn", t);
    Log::write(LogLevel::Info, "PlayerApp", "loaded placeholder scene (1 entity)");

    last_tick_ = std::chrono::steady_clock::now();
    initialized_ = true;
    Log::write(LogLevel::Info, "PlayerApp",
               "ready (" + (config_.headless ? std::string("headless") : "windowed") + ")");
    return true;
}

bool PlayerApp::tick() {
    if (!initialized_) return false;

#if !defined(KEPLER_PLAYER_HEADLESS_ONLY)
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
    return !quit_requested_;
}

void PlayerApp::run() {
    while (tick()) {}
}

void PlayerApp::request_quit() {
    quit_requested_ = true;
}

void PlayerApp::shutdown() {
    if (!initialized_) return;

    if (rhi_) { rhi_->shutdown(); rhi_.reset(); }
    world_.reset();
    engine_.shutdown();

#if !defined(KEPLER_PLAYER_HEADLESS_ONLY)
    if (window_) {
        SDL_DestroyWindow(window_);
        window_ = nullptr;
    }
    if (!config_.headless) SDL_Quit();
#endif

    initialized_ = false;
    Log::write(LogLevel::Info, "PlayerApp", "shutdown complete");
}

} // namespace kepler::player
