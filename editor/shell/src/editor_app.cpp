#include "kepler/editor/editor_app.hpp"
#include "kepler/editor/native_view.hpp"
#include "kepler/core/log.hpp"

#if !defined(KEPLER_EDITOR_HEADLESS_ONLY)
#include <SDL3/SDL.h>
#endif

namespace kepler::editor {

namespace {

// Self-test page used when no React build is available (headless dev / no
// pnpm). Calls window.kepler.call('scene.query', {}) on load and renders the
// JSON result so the bridge round-trip is observable in the page DOM.
constexpr const char* kSelfTestUrl = R"(data:text/html;charset=utf-8,
<!doctype html><html><head><meta charset="utf-8"><title>Kepler bridge self-test</title>
</head><body>
<h1>Kepler bridge self-test</h1>
<pre id="out">awaiting response...</pre>
<script>
(async () => {
  const out = document.getElementById('out');
  if (!window.kepler || !window.kepler.call) {
    out.textContent = 'FAIL: window.kepler.call missing';
    return;
  }
  try {
    const result = await window.kepler.call('scene.query', {});
    out.textContent = 'OK ' + JSON.stringify(result);
  } catch (e) {
    out.textContent = 'ERROR: ' + e.message;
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

    // 1. Install the CEF/NSApp shim BEFORE SDL_Init. SDL3 calls
    //    [NSApplication sharedApplication] during video init; the shim must
    //    have already promoted NSApp to KeplerApplication so SDL latches the
    //    CefAppProtocol-conforming class.
    if (!config_.headless && CefLifecycle::has_cef()) {
        CefLifecycle::install_app_shim();
    }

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
        // SDL_Renderer paints the viewport region while real Vulkan is
        // pending. Picks the platform default (Metal on macOS).
        renderer_ = SDL_CreateRenderer(window_, nullptr);
        if (!renderer_) {
            Log::write(LogLevel::Warn, "EditorApp",
                       std::string("SDL_CreateRenderer failed: ") + SDL_GetError());
        }
    }
#endif

    // 2. Engine + ECS + RHI + MCP host.
    EngineConfig engine_config;
    engine_config.project_name = config_.project_name;
    engine_config.headless = config_.headless;
    if (!engine_.initialize(engine_config)) {
        Log::write(LogLevel::Error, "EditorApp", "engine initialize failed");
#if !defined(KEPLER_EDITOR_HEADLESS_ONLY)
        if (renderer_) { SDL_DestroyRenderer(renderer_); renderer_ = nullptr; }
        if (window_)   { SDL_DestroyWindow(window_); window_ = nullptr; }
        if (!config_.headless) SDL_Quit();
#endif
        return false;
    }
    world_ = std::make_unique<ecs::World>();
    rhi_ = std::make_unique<render::NullRHI>();
    render::RHIConfig rhi_config;
    rhi_config.width  = static_cast<u32>(config_.window_width);
    rhi_config.height = static_cast<u32>(config_.window_height);
    rhi_->initialize(rhi_config);

    if (!mcp_host_.initialize()) {
        Log::write(LogLevel::Warn, "EditorApp", "MCPHost initialize failed");
    }

    // 3. CEF: embed as a child of the SDL window's native view so the React
    //    panels live inside the same OS window as the engine viewport.
    if (!config_.headless && CefLifecycle::has_cef()) {
        std::string url = config_.cef_initial_url;
        if (url.empty()) {
            url = config_.web_root.empty()
                ? std::string(kSelfTestUrl)
                : "kepler://app/index.html";
        }

        void* parent_view = get_native_view(window_);
        const int viewport_w = std::max(0, config_.window_width - config_.panel_width);
        CefChildBounds bounds{
            .x = viewport_w,
            .y = 0,
            .width = config_.panel_width,
            .height = config_.window_height,
        };

        if (!cef_.initialize(config_.argc, config_.argv,
                              config_.cef_resources_dir, &mcp_host_,
                              url, config_.web_root,
                              parent_view, bounds)) {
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

#if !defined(KEPLER_EDITOR_HEADLESS_ONLY)
    if (renderer_) {
        // Fill the whole window with the viewport-region color. The CEF child
        // NSView sits on top of the right portion and paints itself. The
        // renderer's clear is what shows through in the left (viewport) area.
        SDL_SetRenderDrawColor(renderer_, 0x16, 0x1d, 0x2f, 0xff);
        SDL_RenderClear(renderer_);
        SDL_RenderPresent(renderer_);
    }
#endif

    return !quit_requested_;
}

void EditorApp::run() {
    // SDL drives the loop; tick() pumps CefDoMessageLoopWork each frame so
    // CEF stays responsive without owning the run loop.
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
    if (renderer_) {
        SDL_DestroyRenderer(renderer_);
        renderer_ = nullptr;
    }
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
