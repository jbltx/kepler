#include "kepler/editor/cef_lifecycle.hpp"
#include "kepler/core/log.hpp"

#if defined(KEPLER_HAS_CEF)
#  include "include/cef_app.h"
#  include "include/cef_client.h"
#  include "include/wrapper/cef_helpers.h"
#  if defined(__APPLE__)
#    include "include/wrapper/cef_library_loader.h"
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

bool CefLifecycle::is_helper_subprocess(int argc, char* argv[], int& exit_code) {
    exit_code = 0;
#if defined(KEPLER_HAS_CEF)
    // CEF subprocesses are invoked by the framework with --type=<role>.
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

bool CefLifecycle::initialize(int argc, char* argv[], const std::string& resources_dir) {
#if defined(KEPLER_HAS_CEF)
#  if defined(__APPLE__)
    // Load the CEF framework dylib that was copied into the app bundle.
    static CefScopedLibraryLoader loader;
    if (!loader.LoadInMain()) {
        Log::write(LogLevel::Error, "CefLifecycle", "failed to load CEF framework");
        return false;
    }
#  endif

    CefMainArgs main_args(argc, argv);
    CefSettings settings;
    settings.no_sandbox = true;  // production builds should enable sandbox
    settings.windowless_rendering_enabled = false;  // windowed mode (Phase 2)
    settings.multi_threaded_message_loop = false;
    settings.external_message_pump = false;
    if (!resources_dir.empty()) {
        CefString(&settings.resources_dir_path) = resources_dir;
        CefString(&settings.locales_dir_path) = resources_dir + "/locales";
    }

    if (!CefInitialize(main_args, settings, nullptr, nullptr)) {
        Log::write(LogLevel::Error, "CefLifecycle", "CefInitialize failed");
        return false;
    }
    initialized_ = true;
    Log::write(LogLevel::Info, "CefLifecycle", "CEF initialized (windowed mode)");
    return true;
#else
    (void)argc; (void)argv; (void)resources_dir;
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

void CefLifecycle::shutdown() {
    if (!initialized_) return;
#if defined(KEPLER_HAS_CEF)
    CefShutdown();
#endif
    initialized_ = false;
    Log::write(LogLevel::Info, "CefLifecycle", "shut down");
}

} // namespace kepler::editor
