#pragma once

#include "kepler/core/engine.hpp"
#include "kepler/ecs/world.hpp"
#include "kepler/render/rhi.hpp"
#include "kepler/render/vulkan_rhi.hpp"
#include "kepler/render/pipeline_registry.hpp"
#include "kepler/render/scene_renderer.hpp"
#include "kepler/editor/cef_lifecycle.hpp"
#include "kepler/editor/mcp_host.hpp"
#include "kepler/editor/ui_overlay.hpp"

#if defined(KEPLER_HAS_CEF)
#  include "include/cef_base.h"
#endif

#include <atomic>
#include <chrono>
#include <filesystem>
#include <memory>
#include <string>

struct SDL_Window;

namespace kepler::editor {

class KeplerRenderHandler;

/// Configuration for the editor shell.
struct EditorAppConfig {
    std::string project_name = "Kepler Editor";
    int window_width = 1600;
    int window_height = 900;

    bool headless = false;  ///< When true, no SDL window is created (used by tests).
    bool open_devtools = false;  ///< Open Chromium DevTools in a separate window.

    /// Argv forwarded to CefMainArgs. The shell takes a copy.
    int argc = 0;
    char** argv = nullptr;

    /// Directory containing CEF "Resources" assets. Empty means CEF default lookup.
    std::string cef_resources_dir;

    /// Initial URL for the first CEF browser. Defaults to kepler://app/index.html
    /// (the React app) if web_root is set; otherwise to the JS-bridge self-test.
    std::string cef_initial_url;

    /// On-disk directory served via the kepler://app/ scheme. The shell looks
    /// for it at runtime if left empty.
    std::string web_root;

    /// Path to libMoltenVK.dylib (macOS). Auto-detected at runtime if empty.
    std::string moltenvk_path;

    /// Path to a Kepler project to open. Empty = "no project loaded" state
    /// (CEF panel still loads, viewport is just clear color).
    std::filesystem::path project_path;
};

/// Top-level editor application: SDL window + engine + CEF panels.
class EditorApp {
public:
    EditorApp();
    ~EditorApp();

    EditorApp(const EditorApp&) = delete;
    EditorApp& operator=(const EditorApp&) = delete;

    bool initialize(const EditorAppConfig& config);
    bool tick();
    void run();
    void request_quit();
    void shutdown();

    [[nodiscard]] bool is_initialized() const { return initialized_; }
    [[nodiscard]] SDL_Window* window() const { return window_; }
    [[nodiscard]] CefLifecycle& cef() { return cef_; }
    [[nodiscard]] MCPHost& mcp_host() { return mcp_host_; }
    [[nodiscard]] render::VulkanRHI* vulkan_rhi() const {
        return vulkan_active_ ? rhi_.get() : nullptr;
    }

    /// Set the viewport panel rect, in [0..1] fractions of the OS window.
    /// Called from the CEF UI thread when the React side publishes its
    /// `getBoundingClientRect`. Defaults to {0,0,1,1} (full window) so the
    /// editor still renders correctly before the React side has booted.
    void set_viewport_bounds(float x, float y, float w, float h);

    /// Render a single frame (CEF pump + Vulkan present) without polling
    /// SDL events. Called from the SDL_AddEventWatch callback during macOS
    /// live window resize so the editor stays responsive while dragging.
    void render_one_frame();

private:
    bool load_project_pipelines_and_scene();

    EditorAppConfig config_;
    bool initialized_ = false;
    bool quit_requested_ = false;

    SDL_Window* window_ = nullptr;
    Engine engine_;
    std::unique_ptr<ecs::World> world_;
    std::unique_ptr<render::VulkanRHI> rhi_;
    render::PipelineRegistry pipeline_registry_;
    render::SceneRenderer scene_renderer_;
    bool vulkan_active_ = false;
    MCPHost mcp_host_;
    CefLifecycle cef_;
    UIOverlay ui_overlay_;
#if defined(KEPLER_HAS_CEF)
    CefRefPtr<KeplerRenderHandler> render_handler_;
#endif

    // Packed [0..1] fractions of the window. Written on the CEF UI thread,
    // read on the render thread; std::atomic on a 16-byte trivially-copyable
    // struct is lock-free on supported targets.
    struct ViewportBoundsPacked { float x = 0, y = 0, w = 1, h = 1; };
    std::atomic<ViewportBoundsPacked> viewport_bounds_{ViewportBoundsPacked{}};

    std::chrono::steady_clock::time_point last_tick_;
};

} // namespace kepler::editor
