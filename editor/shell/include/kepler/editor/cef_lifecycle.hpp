#pragma once

#include <functional>
#include <string>

namespace kepler::editor {

class MCPHost;

/// Sink invoked when JS calls `viewport.set_bounds`. Coordinates are [0..1]
/// fractions of the OS window. Wired through CefLifecycle → CefAppImpl →
/// KeplerQueryHandler so the editor's `EditorApp::set_viewport_bounds` ends
/// up the actual receiver.
using ViewportBoundsCallback = std::function<void(float x, float y, float w, float h)>;

/// Bounds for an embedded CEF child view (window-local pixels).
struct CefChildBounds {
    int x = 0;
    int y = 0;
    int width = 0;
    int height = 0;
};

/// Owns CefInitialize/CefShutdown for the editor shell.
class CefLifecycle {
public:
    CefLifecycle() = default;
    ~CefLifecycle();

    CefLifecycle(const CefLifecycle&) = delete;
    CefLifecycle& operator=(const CefLifecycle&) = delete;

    static bool is_helper_subprocess(int argc, char* argv[], int& helper_main_exit_code);

    /// Initialize CEF.
    ///   - host:        MCP destination for window.kepler.call queries
    ///   - initial_url: URL the first browser navigates to
    ///   - web_root:    on-disk directory served via kepler://app/ (empty disables)
    ///   - parent_view: when non-null, CEF browser is created as a child of
    ///                  this native view (NSView*/HWND) at `child_bounds`.
    ///                  When null, CEF opens its own top-level window.
    bool initialize(int argc, char* argv[],
                    const std::string& resources_dir,
                    MCPHost* host,
                    const std::string& initial_url,
                    const std::string& web_root,
                    void* parent_view,
                    const CefChildBounds& child_bounds,
                    ViewportBoundsCallback viewport_bounds_cb = {});

    void do_message_loop_work();
    void run_message_loop();
    void quit_message_loop();
    void shutdown();

    [[nodiscard]] bool is_initialized() const { return initialized_; }
    static bool has_cef();

    /// Install the macOS CefAppProtocol/NSApplication shim. Safe no-op on
    /// non-Apple platforms or when CEF is disabled. Must run before SDL_Init
    /// (otherwise SDL latches a default NSApplication into [NSApp]).
    static void install_app_shim();

private:
    bool initialized_ = false;
};

} // namespace kepler::editor
