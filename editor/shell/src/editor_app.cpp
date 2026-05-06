#include "kepler/editor/editor_app.hpp"
#include "kepler/editor/native_view.hpp"
#include "kepler/core/log.hpp"

#if !defined(KEPLER_EDITOR_HEADLESS_ONLY)
#include <SDL3/SDL.h>
#  if defined(KEPLER_HAS_VULKAN)
#    include <SDL3/SDL_vulkan.h>
#  endif
#endif

namespace kepler::editor {

namespace {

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

    // 1. CEF/NSApp shim BEFORE SDL_Init.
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

#  if defined(KEPLER_HAS_VULKAN)
        // Tell SDL which Vulkan dylib to dlopen (we ship MoltenVK in the bundle
        // rather than relying on a system-wide Khronos loader). nullptr =
        // default search.
        const char* mvk_path = config_.moltenvk_path.empty()
            ? nullptr : config_.moltenvk_path.c_str();
        if (!SDL_Vulkan_LoadLibrary(mvk_path)) {
            Log::write(LogLevel::Error, "EditorApp",
                       std::string("SDL_Vulkan_LoadLibrary failed: ") + SDL_GetError());
        }
#  endif

        Uint32 win_flags = SDL_WINDOW_RESIZABLE | SDL_WINDOW_HIGH_PIXEL_DENSITY;
#  if defined(KEPLER_HAS_VULKAN)
        win_flags |= SDL_WINDOW_VULKAN;
#  endif
        window_ = SDL_CreateWindow(
            config_.project_name.c_str(),
            config_.window_width, config_.window_height,
            win_flags);
        if (!window_) {
            Log::write(LogLevel::Error, "EditorApp",
                       std::string("SDL_CreateWindow failed: ") + SDL_GetError());
            SDL_Quit();
            return false;
        }
    }
#endif

    // 2. Engine + ECS + MCP host.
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

    rhi_ = std::make_unique<render::VulkanRHI>();
    render::RHIConfig rhi_config;
    rhi_config.width  = static_cast<u32>(config_.window_width);
    rhi_config.height = static_cast<u32>(config_.window_height);
    rhi_->initialize(rhi_config);

#if !defined(KEPLER_EDITOR_HEADLESS_ONLY) && defined(KEPLER_HAS_VULKAN)
    if (window_) {
        // Bring up real Vulkan: SDL3 supplies extensions, surface creation,
        // and the loader entry point. VulkanRHI handles the rest.
        Uint32 ext_count = 0;
        const char* const* ext_arr = SDL_Vulkan_GetInstanceExtensions(&ext_count);
        std::vector<const char*> extensions;
        if (ext_arr) extensions.assign(ext_arr, ext_arr + ext_count);

        render::VulkanInitParams vk{};
        vk.width = config_.window_width;
        vk.height = config_.window_height;
        vk.required_extensions = std::move(extensions);
        vk.shaders_dir = config_.shaders_dir;
        vk.get_loader = []() -> void* {
            return reinterpret_cast<void*>(SDL_Vulkan_GetVkGetInstanceProcAddr());
        };
        SDL_Window* w = window_;
        vk.create_surface = [w](VkInstance instance) -> VkSurfaceKHR {
            VkSurfaceKHR surface = VK_NULL_HANDLE;
            if (!SDL_Vulkan_CreateSurface(w, instance, nullptr, &surface)) {
                Log::write(LogLevel::Error, "EditorApp",
                           std::string("SDL_Vulkan_CreateSurface failed: ") + SDL_GetError());
                return VK_NULL_HANDLE;
            }
            return surface;
        };
        vulkan_active_ = rhi_->initialize_vulkan(vk);
        if (!vulkan_active_) {
            Log::write(LogLevel::Warn, "EditorApp",
                       "Vulkan device init failed; viewport will be unrendered");
        }
    }
#endif

    if (!mcp_host_.initialize()) {
        Log::write(LogLevel::Warn, "EditorApp", "MCPHost initialize failed");
    }

    // 3. CEF embedded as right-hand child view.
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
               (config_.headless ? "headless" : "windowed") +
               (vulkan_active_ ? ", vulkan" : "") + ")");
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
            } else if (event.type == SDL_EVENT_WINDOW_PIXEL_SIZE_CHANGED &&
                       event.window.windowID == SDL_GetWindowID(window_) &&
                       vulkan_active_ && rhi_) {
                rhi_->resize(event.window.data1, event.window.data2);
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

#if defined(KEPLER_HAS_VULKAN)
    if (vulkan_active_ && rhi_) {
        if (!rhi_->begin_frame()) {
            // Out-of-date swap chain: try to recover at the new pixel size.
            int w = 0, h = 0;
#  if !defined(KEPLER_EDITOR_HEADLESS_ONLY)
            if (window_) SDL_GetWindowSizeInPixels(window_, &w, &h);
#  endif
            if (w > 0 && h > 0) rhi_->resize(w, h);
        } else {
            rhi_->end_frame();
            rhi_->present();
        }
    }
#endif

    return !quit_requested_;
}

void EditorApp::run() {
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

    if (rhi_) {
        rhi_->wait_idle();
        rhi_->shutdown();
        rhi_.reset();
    }
    world_.reset();
    engine_.shutdown();

#if !defined(KEPLER_EDITOR_HEADLESS_ONLY)
    if (window_) {
        SDL_DestroyWindow(window_);
        window_ = nullptr;
#  if defined(KEPLER_HAS_VULKAN)
        SDL_Vulkan_UnloadLibrary();
#  endif
        SDL_Quit();
    }
#endif

    initialized_ = false;
    Log::write(LogLevel::Info, "EditorApp", "shutdown complete");
}

} // namespace kepler::editor
