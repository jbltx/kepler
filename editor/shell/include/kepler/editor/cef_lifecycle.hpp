#pragma once

#include <string>

namespace kepler::editor {

class MCPHost;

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
    bool initialize(int argc, char* argv[],
                    const std::string& resources_dir,
                    MCPHost* host,
                    const std::string& initial_url,
                    const std::string& web_root);

    void do_message_loop_work();
    void run_message_loop();
    void quit_message_loop();
    void shutdown();

    [[nodiscard]] bool is_initialized() const { return initialized_; }
    static bool has_cef();

private:
    bool initialized_ = false;
};

} // namespace kepler::editor
