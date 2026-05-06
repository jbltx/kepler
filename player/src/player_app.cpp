#include "kepler/player/player_app.hpp"
#include "kepler/core/log.hpp"
#include "kepler/core/math.hpp"
#include "kepler/project/loader.hpp"
#include "kepler/scene/loader.hpp"
#include "kepler/scene/instantiate.hpp"

#if !defined(KEPLER_PLAYER_HEADLESS_ONLY)
#include <SDL3/SDL.h>
#  if defined(KEPLER_HAS_VULKAN)
#    include <SDL3/SDL_vulkan.h>
#  endif
#endif

#include <fstream>
#include <vector>

namespace kepler::player {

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

PlayerApp::PlayerApp() = default;

PlayerApp::~PlayerApp() {
    if (initialized_) shutdown();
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
#  if defined(KEPLER_HAS_VULKAN)
        const char* mvk_path = config_.moltenvk_path.empty()
            ? nullptr : config_.moltenvk_path.c_str();
        if (!SDL_Vulkan_LoadLibrary(mvk_path)) {
            Log::write(LogLevel::Error, "PlayerApp",
                       std::string("SDL_Vulkan_LoadLibrary failed: ") + SDL_GetError());
        }
#  endif
        Uint32 win_flags = SDL_WINDOW_RESIZABLE | SDL_WINDOW_HIGH_PIXEL_DENSITY;
#  if defined(KEPLER_HAS_VULKAN)
        win_flags |= SDL_WINDOW_VULKAN;
#  endif
        window_ = SDL_CreateWindow(
            config_.project_name.c_str(),
            config_.window_width, config_.window_height, win_flags);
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

    rhi_ = std::make_unique<render::VulkanRHI>();
    render::RHIConfig rhi_cfg;
    rhi_cfg.width  = static_cast<u32>(config_.window_width);
    rhi_cfg.height = static_cast<u32>(config_.window_height);
    rhi_->initialize(rhi_cfg);

#if !defined(KEPLER_PLAYER_HEADLESS_ONLY) && defined(KEPLER_HAS_VULKAN)
    if (window_) {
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
                Log::write(LogLevel::Error, "PlayerApp",
                           std::string("SDL_Vulkan_CreateSurface failed: ") + SDL_GetError());
                return VK_NULL_HANDLE;
            }
            return surface;
        };
        vulkan_active_ = rhi_->initialize_vulkan(vk);
    }
#endif

    if (!config_.project_path.empty()) {
        if (!load_project_pipelines_and_scene()) {
            Log::write(LogLevel::Warn, "PlayerApp",
                       "project load failed; continuing with empty scene");
        }
    } else {
        // Backwards-compat: a single placeholder entity (no MeshComponent so
        // SceneRenderer skips it).
        Transform t;
        world_->create_entity("PlayerSpawn", t);
    }

    last_tick_ = std::chrono::steady_clock::now();
    initialized_ = true;
    Log::write(LogLevel::Info, "PlayerApp",
               "ready (" + (config_.headless ? std::string("headless") : "windowed") +
               (vulkan_active_ ? ", vulkan" : "") + ")");
    return true;
}

bool PlayerApp::load_project_pipelines_and_scene() {
    auto p = project::load_project(config_.project_path);
    if (!p) return false;
    auto cooked = p->cooked_dir();

    // Build a PipelineDesc per project pipeline by reading the cooked SPIR-V.
    for (const auto& pdef : p->pipelines) {
        render::PipelineDesc desc{};
        desc.name = pdef.name;
        // Hello-triangle defaults: don't back-face-cull (project YAML doesn't
        // describe rasterization state yet — adding that schema is future work).
        desc.rasterization.cull_mode = render::CullMode::None;

        auto vert = read_spv(cooked / "shaders" / (pdef.name + ".vert.spv"));
        auto frag = read_spv(cooked / "shaders" / (pdef.name + ".frag.spv"));
        if (vert.empty() || frag.empty()) {
            Log::write(LogLevel::Error, "PlayerApp",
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

    // Load + instantiate the startup scene from the cooked bundle.
    if (!p->startup_scene.empty()) {
        auto scene_path = cooked / "scenes" / p->startup_scene.filename();
        auto def = scene::load_scene(scene_path);
        if (!def) return false;
        scene::instantiate(*world_, *def);
        Log::write(LogLevel::Info, "PlayerApp",
                   "instantiated " + std::to_string(def->entities.size()) +
                   " entities from " + scene_path.filename().string());
    }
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
            } else if (event.type == SDL_EVENT_WINDOW_PIXEL_SIZE_CHANGED &&
                       window_ && event.window.windowID == SDL_GetWindowID(window_) &&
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

#if defined(KEPLER_HAS_VULKAN)
    if (vulkan_active_ && rhi_) {
        if (!rhi_->begin_frame()) {
            int w = 0, h = 0;
#  if !defined(KEPLER_PLAYER_HEADLESS_ONLY)
            if (window_) SDL_GetWindowSizeInPixels(window_, &w, &h);
#  endif
            if (w > 0 && h > 0) rhi_->resize(w, h);
        } else {
            scene_renderer_.render(*rhi_, *world_, pipeline_registry_);
            rhi_->end_frame();
            rhi_->present();
        }
    }
#endif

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

    if (rhi_) {
        rhi_->wait_idle();
        rhi_->shutdown();
        rhi_.reset();
    }
    pipeline_registry_.clear();
    world_.reset();
    engine_.shutdown();

#if !defined(KEPLER_PLAYER_HEADLESS_ONLY)
    if (window_) {
        SDL_DestroyWindow(window_);
        window_ = nullptr;
    }
    if (!config_.headless) {
#  if defined(KEPLER_HAS_VULKAN)
        SDL_Vulkan_UnloadLibrary();
#  endif
        SDL_Quit();
    }
#endif

    initialized_ = false;
    Log::write(LogLevel::Info, "PlayerApp", "shutdown complete");
}

} // namespace kepler::player
