#pragma once

#include <string>

namespace kepler::editor {

class MCPHost;

/// Owns CefInitialize/CefShutdown for the editor shell.
///
/// Phase 2 wraps CEF in **windowed mode**: CEF creates native subwindows that
/// sit beside the SDL3 viewport region. CefDoMessageLoopWork() is pumped from
/// the main loop each tick.
///
/// When KEPLER_HAS_CEF is not defined (e.g., CEF binaries unavailable) the
/// implementation collapses to a no-op so the rest of the shell still builds
/// and the smoke tests pass.
class CefLifecycle {
public:
    CefLifecycle() = default;
    ~CefLifecycle();

    CefLifecycle(const CefLifecycle&) = delete;
    CefLifecycle& operator=(const CefLifecycle&) = delete;

    /// Detect whether this process invocation is a CEF helper subprocess
    /// (renderer/GPU/utility). When true, `helper_main_exit_code` contains the
    /// exit code the parent main() should return immediately.
    static bool is_helper_subprocess(int argc, char* argv[], int& helper_main_exit_code);

    /// Initialize CEF, wiring `host` as the destination for window.kepler.call
    /// requests from the renderer process.
    bool initialize(int argc, char* argv[],
                    const std::string& resources_dir,
                    MCPHost* host,
                    const std::string& initial_url);

    /// Pump CEF's message loop once; call from the main loop.
    void do_message_loop_work();

    /// Block on CEF's run loop until quit_message_loop is called.
    void run_message_loop();

    /// Request CEF's run loop to exit.
    void quit_message_loop();

    void shutdown();

    [[nodiscard]] bool is_initialized() const { return initialized_; }

    /// True when the build was compiled with CEF support and the runtime
    /// distribution was located.
    static bool has_cef();

private:
    bool initialized_ = false;
};

} // namespace kepler::editor
