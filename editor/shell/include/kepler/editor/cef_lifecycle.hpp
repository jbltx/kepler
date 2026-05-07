#pragma once

#include <functional>
#include <string>

#if defined(KEPLER_HAS_CEF)
#  include "include/cef_base.h"  // CefRefPtr
#endif

namespace kepler::editor {

class MCPHost;
class KeplerRenderHandler;
class CefAppImpl;

/// Sink invoked when JS calls `viewport.set_bounds`. Coordinates are [0..1]
/// fractions of the OS window. Wired through CefLifecycle → CefAppImpl →
/// KeplerQueryHandler so the editor's `EditorApp::set_viewport_bounds` ends
/// up the actual receiver.
using ViewportBoundsCallback = std::function<void(float x, float y, float w, float h)>;

/// Owns CefInitialize/CefShutdown for the editor shell.
class CefLifecycle {
public:
    CefLifecycle() = default;
    ~CefLifecycle();

    CefLifecycle(const CefLifecycle&) = delete;
    CefLifecycle& operator=(const CefLifecycle&) = delete;

    static bool is_helper_subprocess(int argc, char* argv[], int& helper_main_exit_code);

    /// Initialize CEF in **windowless** mode (off-screen rendering). The
    /// browser delivers OnPaint pixel buffers via `render_handler`; the host
    /// composites those into Vulkan. CEF does not create any native window.
    ///   - host:           MCP destination for window.kepler.call queries
    ///   - render_handler: receives OnPaint frames; required (CEF requires
    ///                     a CefRenderHandler in windowless mode).
    ///   - initial_url:    URL the first browser navigates to
    ///   - web_root:       on-disk directory served via kepler://app/
#if defined(KEPLER_HAS_CEF)
    bool initialize(int argc, char* argv[],
                    const std::string& resources_dir,
                    MCPHost* host,
                    CefRefPtr<KeplerRenderHandler> render_handler,
                    const std::string& initial_url,
                    const std::string& web_root,
                    ViewportBoundsCallback viewport_bounds_cb = {},
                    bool open_devtools = false);
#else
    bool initialize(int argc, char* argv[],
                    const std::string& resources_dir,
                    MCPHost* host,
                    void* render_handler,
                    const std::string& initial_url,
                    const std::string& web_root,
                    ViewportBoundsCallback viewport_bounds_cb = {},
                    bool open_devtools = false);
#endif

    void do_message_loop_work();
    void run_message_loop();
    void quit_message_loop();
    void shutdown();

    [[nodiscard]] bool is_initialized() const { return initialized_; }
    static bool has_cef();

#if defined(KEPLER_HAS_CEF)
    /// CefApp held alive across this lifecycle. Used by EditorApp to walk
    /// app → client → browser for SDL → CEF input forwarding. Defined
    /// out-of-line so cef_lifecycle.hpp can forward-declare CefAppImpl.
    [[nodiscard]] CefRefPtr<CefAppImpl> app() const;
#endif

    /// Install the macOS CefAppProtocol/NSApplication shim. Safe no-op on
    /// non-Apple platforms or when CEF is disabled. Must run before SDL_Init
    /// (otherwise SDL latches a default NSApplication into [NSApp]).
    static void install_app_shim();

private:
    bool initialized_ = false;
#if defined(KEPLER_HAS_CEF)
    CefRefPtr<CefAppImpl> app_;
#endif
};

} // namespace kepler::editor
