#include "kepler/editor/editor_app.hpp"
#include "kepler/core/log.hpp"

#if !defined(KEPLER_EDITOR_HEADLESS_ONLY)
#include <SDL3/SDL.h>
#endif

namespace kepler::editor {

namespace {

// Self-test page for the JS bridge. Calls window.kepler.call('scene.query', {})
// on load and renders the JSON result. If this renders, the bridge is working.
constexpr const char* kSelfTestUrl = R"(data:text/html;charset=utf-8,
<!doctype html><html><head><meta charset="utf-8"><title>Kepler bridge self-test</title>
</head><body>
<h1>Kepler bridge self-test</h1>
<pre id="out">awaiting response...</pre>
<script>
console.log('SELF-TEST: typeof window.kepler = ' + typeof window.kepler);
console.log('SELF-TEST: typeof window._kepler_query = ' + typeof window._kepler_query);
(async () => {
  const out = document.getElementById('out');
  if (!window.kepler || !window.kepler.call) {
    out.textContent = 'FAIL: window.kepler.call missing';
    console.log('SELF-TEST: FAIL window.kepler.call missing');
    return;
  }
  try {
    console.log('SELF-TEST: calling scene.query');
    const result = await window.kepler.call('scene.query', {});
    out.textContent = 'OK ' + JSON.stringify(result);
    console.log('SELF-TEST: OK ' + JSON.stringify(result));
  } catch (e) {
    out.textContent = 'ERROR: ' + e.message;
    console.log('SELF-TEST: ERROR ' + e.message);
  }
})();
</script></body></html>)";

} // namespace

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

    // Engine first (cheap; needed for MCPHost handlers).
    EngineConfig engine_config;
    engine_config.project_name = config_.project_name;
    engine_config.headless = config_.headless;
    if (!engine_.initialize(engine_config)) {
        Log::write(LogLevel::Error, "EditorApp", "engine initialize failed");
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

    // CEF (when compiled in and not headless). CEF owns NSApp on macOS so we
    // skip SDL while CEF is active in this initial spike — SDL co-existence
    // arrives in a follow-up.
    bool cef_started = false;
    if (!config_.headless && CefLifecycle::has_cef()) {
        std::string url = config_.cef_initial_url;
        if (url.empty()) {
            url = config_.web_root.empty()
                ? std::string(kSelfTestUrl)
                : "kepler://app/index.html";
        }
        if (cef_.initialize(config_.argc, config_.argv,
                             config_.cef_resources_dir, &mcp_host_,
                             url, config_.web_root)) {
            cef_started = true;
        } else {
            Log::write(LogLevel::Warn, "EditorApp",
                       "CEF initialize failed; falling back to SDL window");
        }
    }

#if !defined(KEPLER_EDITOR_HEADLESS_ONLY)
    if (!config_.headless && !cef_started) {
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

    last_tick_ = std::chrono::steady_clock::now();
    initialized_ = true;

    Log::write(LogLevel::Info, "EditorApp",
               "initialized (" + config_.project_name + ", " +
               (config_.headless ? "headless" :
                cef_started ? "cef" : "sdl") + ")");
    return true;
}

bool EditorApp::tick() {
    if (!initialized_) {
        return false;
    }

#if !defined(KEPLER_EDITOR_HEADLESS_ONLY)
    if (window_) {
        SDL_Event event;
        while (SDL_PollEvent(&event)) {
            if (event.type == SDL_EVENT_QUIT ||
                (event.type == SDL_EVENT_WINDOW_CLOSE_REQUESTED &&
                 event.window.windowID == SDL_GetWindowID(window_))) {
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
    // CEF mode: hand the main thread to CEF; engine ticks happen via the
    // browser process handler's idle path in a follow-up. For now, the engine
    // is initialized but not actively ticking while CEF runs the loop.
    if (cef_.is_initialized()) {
        cef_.run_message_loop();
        return;
    }
    while (tick()) {}
}

void EditorApp::request_quit() {
    quit_requested_ = true;
    if (cef_.is_initialized()) {
        cef_.quit_message_loop();
    }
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
        SDL_Quit();
    }
#endif

    initialized_ = false;
    Log::write(LogLevel::Info, "EditorApp", "shutdown complete");
}

} // namespace kepler::editor
