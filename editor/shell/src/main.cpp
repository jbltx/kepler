#include "kepler/editor/editor_app.hpp"
#include "kepler/editor/cef_lifecycle.hpp"
#include "kepler/core/log.hpp"

#include <array>
#include <cstdio>
#include <filesystem>
#include <iostream>
#include <string>

#if defined(__APPLE__)
#  include <mach-o/dyld.h>
#endif

namespace {

std::string executable_dir() {
#if defined(__APPLE__)
    char buf[4096];
    uint32_t size = sizeof(buf);
    if (_NSGetExecutablePath(buf, &size) != 0) return {};
    std::error_code ec;
    auto p = std::filesystem::canonical(buf, ec);
    if (ec) return {};
    return p.parent_path().string();
#else
    return std::filesystem::current_path().string();
#endif
}

std::string find_web_root() {
    namespace fs = std::filesystem;
    fs::path exe_dir = executable_dir();
    if (exe_dir.empty()) return {};
    const std::array<fs::path, 3> candidates = {
        exe_dir / ".." / "Resources" / "web",
        exe_dir / "web",
        exe_dir / ".." / "web",
    };
    for (const auto& c : candidates) {
        std::error_code ec;
        auto canon = fs::canonical(c, ec);
        if (!ec && fs::exists(canon / "index.html")) return canon.string();
    }
    return {};
}

std::string find_moltenvk() {
    namespace fs = std::filesystem;
    fs::path exe_dir = executable_dir();
    if (exe_dir.empty()) return {};
    const std::array<fs::path, 3> candidates = {
        exe_dir / ".." / "Frameworks" / "libMoltenVK.dylib",
        exe_dir / "libMoltenVK.dylib",
        exe_dir / ".." / "lib" / "libMoltenVK.dylib",
    };
    for (const auto& c : candidates) {
        std::error_code ec;
        auto canon = fs::canonical(c, ec);
        if (!ec && fs::exists(canon)) return canon.string();
    }
    return {};
}

} // namespace

static void print_usage(const char* program) {
    std::cout << "Usage: " << program << " [options]\n"
              << "\n"
              << "Options:\n"
              << "  --project <path>     Open a Kepler project (directory with kepler.yaml)\n"
              << "  --window-name <s>    Title shown in the window chrome\n"
              << "  --width  <px>        Window width  (default: 1600)\n"
              << "  --height <px>        Window height (default: 900)\n"
              << "  --headless           Run without opening any window\n"
              << "  --ticks <n>          Run N ticks then exit (debugging)\n"
              << "  --cef-resources <p>  Directory containing CEF Resources assets\n"
              << "  --web-root <p>       Override the on-disk dir served via kepler://app/\n"
              << "  --url <url>          Initial URL to load (defaults to kepler://app/index.html)\n"
              << "  --devtools           Open Chromium DevTools in a separate window\n"
              << "  --help               Show this help message\n";
}

int main(int argc, char* argv[]) {
    std::setvbuf(stdout, nullptr, _IOLBF, 0);
    std::setvbuf(stderr, nullptr, _IOLBF, 0);

    {
        int helper_exit_code = 0;
        if (kepler::editor::CefLifecycle::is_helper_subprocess(argc, argv, helper_exit_code)) {
            return helper_exit_code;
        }
    }

    kepler::editor::EditorAppConfig config;
    config.argc = argc;
    config.argv = argv;
    int finite_ticks = -1;

    for (int i = 1; i < argc; ++i) {
        const std::string arg = argv[i];
        if (arg == "--help" || arg == "-h") {
            print_usage(argv[0]); return 0;
        } else if (arg == "--project"       && i + 1 < argc) { config.project_path     = argv[++i]; }
          else if (arg == "--window-name"   && i + 1 < argc) { config.project_name     = argv[++i]; }
          else if (arg == "--width"         && i + 1 < argc) { config.window_width     = std::stoi(argv[++i]); }
          else if (arg == "--height"        && i + 1 < argc) { config.window_height    = std::stoi(argv[++i]); }
          else if (arg == "--headless")                       { config.headless         = true; }
          else if (arg == "--ticks"         && i + 1 < argc) { finite_ticks            = std::stoi(argv[++i]); }
          else if (arg == "--cef-resources" && i + 1 < argc) { config.cef_resources_dir = argv[++i]; }
          else if (arg == "--web-root"      && i + 1 < argc) { config.web_root         = argv[++i]; }
          else if (arg == "--url"           && i + 1 < argc) { config.cef_initial_url  = argv[++i]; }
          else if (arg == "--devtools")                       { config.open_devtools    = true; }
          else {
              std::cerr << "Unknown option: " << arg << "\n";
              print_usage(argv[0]);
              return 1;
          }
    }

    if (config.web_root.empty()) {
        config.web_root = find_web_root();
        if (!config.web_root.empty()) {
            kepler::Log::write(kepler::LogLevel::Info, "main", "web root: " + config.web_root);
        } else {
            kepler::Log::write(kepler::LogLevel::Warn, "main",
                               "no web root found; falling back to JS-bridge self-test");
        }
    }

    if (config.moltenvk_path.empty()) {
        config.moltenvk_path = find_moltenvk();
        if (!config.moltenvk_path.empty()) {
            kepler::Log::write(kepler::LogLevel::Info, "main", "MoltenVK: " + config.moltenvk_path);
        }
    }

    if (!config.project_path.empty()) {
        kepler::Log::write(kepler::LogLevel::Info, "main",
                           "project: " + config.project_path.string());
    }

    kepler::editor::EditorApp app;
    if (!app.initialize(config)) {
        kepler::Log::write(kepler::LogLevel::Fatal, "main", "Failed to initialize editor");
        return 1;
    }

    if (finite_ticks >= 0) {
        for (int i = 0; i < finite_ticks; ++i) {
            if (!app.tick()) break;
        }
    } else {
        app.run();
    }

    app.shutdown();
    return 0;
}
