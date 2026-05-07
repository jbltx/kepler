#include "kepler/editor/editor_app.hpp"
#include "kepler/core/log.hpp"
#include "kepler/project/loader.hpp"
#include "kepler/project/render_interop.hpp"
#include "kepler/scene/loader.hpp"
#include "kepler/scene/instantiate.hpp"

#if defined(KEPLER_HAS_CEF)
#  include "kepler/editor/cef_app_impl.hpp"
#  include "kepler/editor/cef_client_impl.hpp"
#  include "kepler/editor/render_handler.hpp"
#  include "include/cef_browser.h"
#endif

#include <fstream>
#include <vector>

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
        // Note: live-resize redraw on macOS needs an NSWindow delegate
        // observer or render thread (SDL_AddEventWatch alone leaks resources
        // when fired at high frequency mid-drag). Deferred to a follow-up.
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

    if (!config_.project_path.empty()) {
        if (!load_project_pipelines_and_scene()) {
            Log::write(LogLevel::Warn, "EditorApp",
                       "project load failed; viewport will only show clear color");
        }
    }

    // 3. UI overlay (Vulkan texture + alpha-blended quad over the scene) and
    //    windowless CEF (renders into the overlay's texture via OnPaint).
    if (vulkan_active_ && rhi_ && !config_.headless) {
        if (!ui_overlay_.initialize(*rhi_)) {
            Log::write(LogLevel::Warn, "EditorApp",
                       "UI overlay init failed; React panels will not be visible");
        }
    }

    if (!config_.headless && CefLifecycle::has_cef()) {
        std::string url = config_.cef_initial_url;
        if (url.empty()) {
            url = config_.web_root.empty()
                ? std::string(kSelfTestUrl)
                : "kepler://app/index.html";
        }
        // Hand the project path to React via a URL query param so the App
        // skips HomePage and goes straight to EditorWorkspace.
        if (!config_.project_path.empty() &&
            url.rfind("kepler://app/", 0) == 0 &&
            url.find('?') == std::string::npos) {
            const std::string raw = config_.project_path.string();
            std::string enc;
            enc.reserve(raw.size() * 2);
            for (unsigned char c : raw) {
                if (std::isalnum(c) || c == '/' || c == '-' || c == '_' || c == '.') {
                    enc.push_back(static_cast<char>(c));
                } else {
                    char buf[4];
                    std::snprintf(buf, sizeof(buf), "%%%02X", c);
                    enc.append(buf);
                }
            }
            url += "?project=" + enc;
        }

        ViewportBoundsCallback viewport_cb =
            [this](float x, float y, float w, float h) {
                set_viewport_bounds(x, y, w, h);
            };
#if defined(KEPLER_HAS_CEF)
        render_handler_ = new KeplerRenderHandler();
        if (rhi_) {
            auto ext = rhi_->current_extent();
            float dpr = 1.0f;
#  if !defined(KEPLER_EDITOR_HEADLESS_ONLY)
            if (window_) {
                int win_w = 0, win_h = 0;
                SDL_GetWindowSize(window_, &win_w, &win_h);
                if (win_w > 0) dpr = static_cast<float>(ext.width) / static_cast<float>(win_w);
            }
#  endif
            const int css_w = static_cast<int>(static_cast<float>(ext.width)  / dpr);
            const int css_h = static_cast<int>(static_cast<float>(ext.height) / dpr);
            render_handler_->set_view_size(css_w, css_h, dpr);
        }
        if (!cef_.initialize(config_.argc, config_.argv,
                              config_.cef_resources_dir, &mcp_host_,
                              render_handler_,
                              url, config_.web_root,
                              std::move(viewport_cb),
                              config_.open_devtools)) {
            Log::write(LogLevel::Warn, "EditorApp",
                       "CEF initialize failed; continuing without web panels");
        }
#endif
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
#if defined(KEPLER_HAS_CEF)
        // Resolve the active CEF browser once per tick for input forwarding.
        CefRefPtr<CefBrowser> cef_browser;
        if (auto app = cef_.app()) {
            if (auto client = app->client()) {
                cef_browser = client->first_browser();
            }
        }
        auto cef_modifiers = []() -> uint32_t {
            uint32_t m = 0;
            SDL_Keymod km = SDL_GetModState();
            if (km & SDL_KMOD_SHIFT) m |= EVENTFLAG_SHIFT_DOWN;
            if (km & SDL_KMOD_CTRL)  m |= EVENTFLAG_CONTROL_DOWN;
            if (km & SDL_KMOD_ALT)   m |= EVENTFLAG_ALT_DOWN;
            if (km & SDL_KMOD_GUI)   m |= EVENTFLAG_COMMAND_DOWN;
            if (km & SDL_KMOD_CAPS)  m |= EVENTFLAG_CAPS_LOCK_ON;
            return m;
        };
#endif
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
                // UIOverlay reallocates lazily inside upload() once CEF
                // delivers OnPaint at the new size — keeps the OLD texture
                // visible across the resize so the React UI doesn't blink.
#if defined(KEPLER_HAS_CEF)
                if (render_handler_) {
                    int win_w = 0, win_h = 0;
                    SDL_GetWindowSize(window_, &win_w, &win_h);
                    float dpr = (win_w > 0)
                        ? static_cast<float>(event.window.data1) / win_w : 1.0f;
                    const int css_w = static_cast<int>(event.window.data1 / dpr);
                    const int css_h = static_cast<int>(event.window.data2 / dpr);
                    render_handler_->set_view_size(css_w, css_h, dpr);
                    if (cef_browser) cef_browser->GetHost()->WasResized();
                }
#endif
            }
#if defined(KEPLER_HAS_CEF)
            else if (cef_browser) {
                auto host = cef_browser->GetHost();
                switch (event.type) {
                case SDL_EVENT_MOUSE_MOTION: {
                    CefMouseEvent me;
                    me.x = static_cast<int>(event.motion.x);
                    me.y = static_cast<int>(event.motion.y);
                    me.modifiers = cef_modifiers();
                    host->SendMouseMoveEvent(me, /*mouseLeave=*/false);
                    break;
                }
                case SDL_EVENT_MOUSE_BUTTON_DOWN:
                case SDL_EVENT_MOUSE_BUTTON_UP: {
                    CefMouseEvent me;
                    me.x = static_cast<int>(event.button.x);
                    me.y = static_cast<int>(event.button.y);
                    me.modifiers = cef_modifiers();
                    cef_mouse_button_type_t btn = MBT_LEFT;
                    if (event.button.button == SDL_BUTTON_RIGHT)  btn = MBT_RIGHT;
                    if (event.button.button == SDL_BUTTON_MIDDLE) btn = MBT_MIDDLE;
                    bool up = (event.type == SDL_EVENT_MOUSE_BUTTON_UP);
                    host->SendMouseClickEvent(me, btn, up, event.button.clicks);
                    break;
                }
                case SDL_EVENT_MOUSE_WHEEL: {
                    CefMouseEvent me;
                    float mx = 0, my = 0;
                    SDL_GetMouseState(&mx, &my);
                    me.x = static_cast<int>(mx);
                    me.y = static_cast<int>(my);
                    me.modifiers = cef_modifiers();
                    host->SendMouseWheelEvent(me,
                        static_cast<int>(event.wheel.x * 120),
                        static_cast<int>(event.wheel.y * 120));
                    break;
                }
                case SDL_EVENT_KEY_DOWN:
                case SDL_EVENT_KEY_UP: {
                    CefKeyEvent ke;
                    ke.type = (event.type == SDL_EVENT_KEY_DOWN)
                              ? KEYEVENT_RAWKEYDOWN : KEYEVENT_KEYUP;
                    ke.modifiers = cef_modifiers();
                    ke.windows_key_code = static_cast<int>(event.key.key);
                    ke.native_key_code  = static_cast<int>(event.key.scancode);
                    host->SendKeyEvent(ke);
                    break;
                }
                case SDL_EVENT_TEXT_INPUT: {
                    // SDL gives us UTF-8; CEF wants wchar_t character. Decode
                    // the first codepoint (sufficient for ASCII / BMP input).
                    const char* s = event.text.text;
                    if (!s || !*s) break;
                    wchar_t ch = 0;
                    unsigned char c0 = static_cast<unsigned char>(s[0]);
                    if (c0 < 0x80) {
                        ch = c0;
                    } else if ((c0 & 0xE0) == 0xC0 && s[1]) {
                        ch = static_cast<wchar_t>((c0 & 0x1F) << 6) |
                             (static_cast<unsigned char>(s[1]) & 0x3F);
                    }
                    if (ch == 0) break;
                    CefKeyEvent ke;
                    ke.type = KEYEVENT_CHAR;
                    ke.modifiers = cef_modifiers();
                    ke.character = ch;
                    ke.unmodified_character = ch;
                    ke.windows_key_code = static_cast<int>(ch);
                    ke.native_key_code = 0;
                    host->SendKeyEvent(ke);
                    break;
                }
                default: break;
                }
            }
#endif
        }
    }
#endif

    render_one_frame();
    return !quit_requested_;
}

void EditorApp::render_one_frame() {
    if (!initialized_) return;

    auto now = std::chrono::steady_clock::now();
    float dt = std::chrono::duration<float>(now - last_tick_).count();
    last_tick_ = now;
    if (world_) world_->tick(dt);

    if (cef_.is_initialized()) {
        cef_.do_message_loop_work();
    }

#if defined(KEPLER_HAS_VULKAN)
    if (vulkan_active_ && rhi_) {
        auto vb = viewport_bounds_.load(std::memory_order_relaxed);
        rhi_->set_viewport_rect(render::VulkanRHI::ViewportRect{vb.x, vb.y, vb.w, vb.h});
        if (!rhi_->begin_frame_acquire()) {
            int w = 0, h = 0;
#  if !defined(KEPLER_EDITOR_HEADLESS_ONLY)
            if (window_) SDL_GetWindowSizeInPixels(window_, &w, &h);
#  endif
            if (w > 0 && h > 0) {
                rhi_->resize(w, h);
            }
        } else {
#if defined(KEPLER_HAS_CEF)
            if (render_handler_) {
                auto frame = render_handler_->take_latest_paint();
                if (frame.dirty) {
                    ui_overlay_.upload(frame.bgra.data(), frame.w, frame.h,
                                       rhi_->current_command_buffer());
                }
            }
#endif
            rhi_->begin_render_pass();
            scene_renderer_.render(*rhi_, *world_, pipeline_registry_);
            ui_overlay_.draw(rhi_->current_command_buffer(), rhi_->current_extent());
            rhi_->end_frame();
            rhi_->present();
        }
    }
#endif
}

namespace {
std::vector<u8> read_spv(const std::filesystem::path& path) {
    std::ifstream f(path, std::ios::binary | std::ios::ate);
    if (!f) return {};
    auto size = static_cast<std::streamsize>(f.tellg());
    std::vector<u8> buf(static_cast<size_t>(size));
    f.seekg(0);
    f.read(reinterpret_cast<char*>(buf.data()), size);
    return buf;
}
} // namespace

bool EditorApp::load_project_pipelines_and_scene() {
    auto p = project::load_project(config_.project_path);
    if (!p) return false;
    auto cooked = p->cooked_dir();

    for (const auto& pdef : p->pipelines) {
        render::PipelineDesc desc{};
        desc.name = pdef.name;
        project::apply_to(pdef.rasterization, desc.rasterization);

        auto vert = read_spv(cooked / "shaders" / (pdef.name + ".vert.spv"));
        auto frag = read_spv(cooked / "shaders" / (pdef.name + ".frag.spv"));
        if (vert.empty() || frag.empty()) {
            Log::write(LogLevel::Error, "EditorApp",
                       "missing cooked SPIR-V for pipeline `" + pdef.name + "` in " + cooked.string());
            return false;
        }

        render::ShaderModule vs;
        vs.name = pdef.name + ".vert";
        vs.stage = render::ShaderStage::Vertex;
        vs.entry_point = pdef.vertex.entry;
        vs.bytecode = std::move(vert);
        desc.shaders.push_back(std::move(vs));

        render::ShaderModule fs;
        fs.name = pdef.name + ".frag";
        fs.stage = render::ShaderStage::Fragment;
        fs.entry_point = pdef.fragment.entry;
        fs.bytecode = std::move(frag);
        desc.shaders.push_back(std::move(fs));

        if (vulkan_active_) {
            auto handle = rhi_->create_pipeline(desc);
            if (handle == render::kInvalidPipelineHandle) return false;
            pipeline_registry_.register_pipeline(pdef.name, handle);
        }
    }

    if (!p->startup_scene.empty()) {
        auto scene_path = cooked / "scenes" / p->startup_scene.filename();
        auto def = scene::load_scene(scene_path);
        if (!def) return false;
        scene::instantiate(*world_, *def);
        Log::write(LogLevel::Info, "EditorApp",
                   "instantiated " + std::to_string(def->entities.size()) +
                   " entities from " + scene_path.filename().string());
    }
    return true;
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

void EditorApp::set_viewport_bounds(float x, float y, float w, float h) {
    auto clamp01 = [](float v) { return v < 0.f ? 0.f : (v > 1.f ? 1.f : v); };
    ViewportBoundsPacked b{ clamp01(x), clamp01(y), clamp01(w), clamp01(h) };
    viewport_bounds_.store(b, std::memory_order_relaxed);
}

void EditorApp::shutdown() {
    if (!initialized_) {
        return;
    }

    if (cef_.is_initialized()) {
        cef_.shutdown();
    }
#if defined(KEPLER_HAS_CEF)
    // Release our reference to the render handler AFTER CEF has fully shut
    // down — CEF holds its own ref through the browser lifecycle. Dropping
    // the handle here finishes the destruction.
    render_handler_ = nullptr;
#endif
    mcp_host_.shutdown();

    // Release UI overlay before shutting down the RHI; it owns Vulkan
    // resources allocated against the RHI's device.
    ui_overlay_.shutdown();

    if (rhi_) {
        rhi_->wait_idle();
        rhi_->shutdown();
        rhi_.reset();
    }
    pipeline_registry_.clear();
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
