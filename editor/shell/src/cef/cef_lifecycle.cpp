#include "kepler/editor/cef_lifecycle.hpp"
#include "kepler/core/log.hpp"

#if defined(KEPLER_HAS_CEF)
#  include "kepler/editor/cef_app_impl.hpp"
#  include "include/cef_app.h"
#  include "include/wrapper/cef_helpers.h"
#  if defined(__APPLE__)
#    include "include/wrapper/cef_library_loader.h"
#    include "kepler/editor/macos_app_shim.hpp"
#  endif
#endif

namespace kepler::editor {

bool CefLifecycle::has_cef() {
#if defined(KEPLER_HAS_CEF)
    return true;
#else
    return false;
#endif
}

void CefLifecycle::install_app_shim() {
#if defined(KEPLER_HAS_CEF) && defined(__APPLE__)
    install_cef_app_shim();
#endif
}

bool CefLifecycle::is_helper_subprocess(int argc, char* argv[], int& exit_code) {
    exit_code = 0;
#if defined(KEPLER_HAS_CEF)
    for (int i = 1; i < argc; ++i) {
        if (argv[i] && std::string(argv[i]).rfind("--type=", 0) == 0) {
            CefMainArgs main_args(argc, argv);
            exit_code = CefExecuteProcess(main_args, nullptr, nullptr);
            return true;
        }
    }
    return false;
#else
    (void)argc; (void)argv;
    return false;
#endif
}

CefLifecycle::~CefLifecycle() {
    if (initialized_) {
        shutdown();
    }
}

bool CefLifecycle::initialize(int argc, char* argv[],
                               const std::string& resources_dir,
                               MCPHost* host,
                               const std::string& initial_url,
                               const std::string& web_root,
                               void* parent_view,
                               const CefChildBounds& child_bounds,
                               ViewportBoundsCallback viewport_bounds_cb) {
#if defined(KEPLER_HAS_CEF)
#  if defined(__APPLE__)
    static CefScopedLibraryLoader loader;
    if (!loader.LoadInMain()) {
        Log::write(LogLevel::Error, "CefLifecycle", "failed to load CEF framework");
        return false;
    }
#  endif

    CefMainArgs main_args(argc, argv);
    CefSettings settings;
    settings.no_sandbox = true;
    settings.windowless_rendering_enabled = false;
    settings.multi_threaded_message_loop = false;
    settings.external_message_pump = false;
    if (!resources_dir.empty()) {
        CefString(&settings.resources_dir_path) = resources_dir;
        CefString(&settings.locales_dir_path) = resources_dir + "/locales";
    }
    // Persistent cache path silences the "process singleton" warning and lets
    // CEF deduplicate launches. Per-user, no privilege required.
    if (const char* home = std::getenv("HOME")) {
        std::string cache_dir = std::string(home) + "/Library/Caches/Kepler/CEF";
        CefString(&settings.root_cache_path) = cache_dir;
    }

    // App shim is installed by the host (must run before SDL_Init).

    CefRefPtr<CefAppImpl> app(new CefAppImpl(host, initial_url, web_root,
                                              parent_view, child_bounds,
                                              std::move(viewport_bounds_cb)));
    if (!CefInitialize(main_args, settings, app, nullptr)) {
        Log::write(LogLevel::Error, "CefLifecycle", "CefInitialize failed");
        return false;
    }
    initialized_ = true;
    Log::write(LogLevel::Info, "CefLifecycle", "CEF initialized (windowed mode)");
    return true;
#else
    (void)argc; (void)argv; (void)resources_dir; (void)host;
    (void)initial_url; (void)web_root; (void)parent_view; (void)child_bounds;
    (void)viewport_bounds_cb;
    Log::write(LogLevel::Info, "CefLifecycle",
               "built without KEPLER_HAS_CEF; CEF integration is a no-op");
    initialized_ = true;
    return true;
#endif
}

void CefLifecycle::do_message_loop_work() {
#if defined(KEPLER_HAS_CEF)
    if (initialized_) {
        CefDoMessageLoopWork();
    }
#endif
}

void CefLifecycle::run_message_loop() {
#if defined(KEPLER_HAS_CEF)
    if (initialized_) {
        CefRunMessageLoop();
    }
#endif
}

void CefLifecycle::quit_message_loop() {
#if defined(KEPLER_HAS_CEF)
    if (initialized_) {
        CefQuitMessageLoop();
    }
#endif
}

void CefLifecycle::shutdown() {
    if (!initialized_) return;
#if defined(KEPLER_HAS_CEF)
    CefShutdown();
#endif
    initialized_ = false;
    Log::write(LogLevel::Info, "CefLifecycle", "shut down");
}

} // namespace kepler::editor
