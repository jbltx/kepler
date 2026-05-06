#include "kepler/editor/editor_app.hpp"
#include "kepler/editor/cef_lifecycle.hpp"
#include "kepler/core/log.hpp"

#include <cstdio>
#include <filesystem>
#include <iostream>
#include <string>

#if defined(__APPLE__)
#  include <mach-o/dyld.h>
#endif

namespace {

/// Returns the directory of the running executable. Used to anchor relative
/// resource lookups (CEF Resources, web app dist) regardless of cwd.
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
    // Linux/Windows: TODO. Falls back to cwd until those targets are exercised.
    return std::filesystem::current_path().string();
#endif
}

/// Find the React app build output. On macOS the bundle layout is
/// `<App>.app/Contents/MacOS/<exe>` and resources sit at `../Resources/web/`.
/// Linux/Windows put it next to the binary.
std::string find_web_root() {
    namespace fs = std::filesystem;
    fs::path exe_dir = executable_dir();
    if (exe_dir.empty()) return {};

    const std::array<fs::path, 3> candidates = {
        exe_dir / ".." / "Resources" / "web",  // macOS .app bundle
        exe_dir / "web",                         // Linux/Windows POST_BUILD layout
        exe_dir / ".." / "web",                  // alt: build/.../web next to bin
    };
    for (const auto& c : candidates) {
        std::error_code ec;
        auto canon = fs::canonical(c, ec);
        if (!ec && fs::exists(canon / "index.html")) {
            return canon.string();
        }
    }
    return {};
}

/// Find the staged SPIR-V shader directory. POST_BUILD copies *.spv into
/// `<App>.app/Contents/Resources/shaders/` (macOS bundle) or
/// `<exe-dir>/shaders/` (player layout).
std::string find_shaders_dir() {
    namespace fs = std::filesystem;
    fs::path exe_dir = executable_dir();
    if (exe_dir.empty()) return {};
    const std::array<fs::path, 3> candidates = {
        exe_dir / ".." / "Resources" / "shaders",
        exe_dir / "shaders",
        exe_dir / ".." / "shaders",
    };
    for (const auto& c : candidates) {
        std::error_code ec;
        auto canon = fs::canonical(c, ec);
        if (!ec && fs::exists(canon / "triangle.vert.spv")) return canon.string();
    }
    return {};
}

/// Find libMoltenVK.dylib next to the binary. The CMake POST_BUILD step copies
/// it into the .app bundle's Frameworks/ directory.
std::string find_moltenvk() {
    namespace fs = std::filesystem;
    fs::path exe_dir = executable_dir();
    if (exe_dir.empty()) return {};
    const std::array<fs::path, 3> candidates = {
        exe_dir / ".." / "Frameworks" / "libMoltenVK.dylib",  // macOS .app bundle
        exe_dir / "libMoltenVK.dylib",                          // next to player exe
        exe_dir / ".." / "lib" / "libMoltenVK.dylib",           // alt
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
              << "  --project <name>    Project name shown in the title bar\n"
              << "  --width  <px>       Window width  (default: 1600)\n"
              << "  --height <px>       Window height (default: 900)\n"
              << "  --headless          Run without opening any window\n"
              << "  --ticks <n>         Run N ticks then exit (debugging)\n"
              << "  --cef-resources <p> Directory containing CEF Resources assets\n"
              << "  --web-root <p>      Override the on-disk dir served via kepler://app/\n"
              << "  --url <url>         Initial URL to load (defaults to kepler://app/index.html)\n"
              << "  --help              Show this help message\n";
}

int main(int argc, char* argv[]) {
    // Engine logs go to std::cout, which is block-buffered when stdout is
    // redirected to a file. Force line buffering so logs survive the
    // hard kills used during development testing.
    std::setvbuf(stdout, nullptr, _IOLBF, 0);
    std::setvbuf(stderr, nullptr, _IOLBF, 0);

    // CEF spawns helper subprocesses (renderer/GPU/utility) by re-invoking us
    // with --type=<role>. Detect this and route to CefExecuteProcess before
    // doing any other initialization.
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
            print_usage(argv[0]);
            return 0;
        } else if (arg == "--project" && i + 1 < argc) {
            config.project_name = argv[++i];
        } else if (arg == "--width" && i + 1 < argc) {
            config.window_width = std::stoi(argv[++i]);
        } else if (arg == "--height" && i + 1 < argc) {
            config.window_height = std::stoi(argv[++i]);
        } else if (arg == "--headless") {
            config.headless = true;
        } else if (arg == "--ticks" && i + 1 < argc) {
            finite_ticks = std::stoi(argv[++i]);
        } else if (arg == "--cef-resources" && i + 1 < argc) {
            config.cef_resources_dir = argv[++i];
        } else if (arg == "--web-root" && i + 1 < argc) {
            config.web_root = argv[++i];
        } else if (arg == "--url" && i + 1 < argc) {
            config.cef_initial_url = argv[++i];
        } else {
            std::cerr << "Unknown option: " << arg << "\n";
            print_usage(argv[0]);
            return 1;
        }
    }

    if (config.web_root.empty()) {
        config.web_root = find_web_root();
        if (!config.web_root.empty()) {
            kepler::Log::write(kepler::LogLevel::Info, "main",
                               "web root: " + config.web_root);
        } else {
            kepler::Log::write(kepler::LogLevel::Warn, "main",
                               "no web root found; falling back to JS-bridge self-test");
        }
    }

    if (config.moltenvk_path.empty()) {
        config.moltenvk_path = find_moltenvk();
        if (!config.moltenvk_path.empty()) {
            kepler::Log::write(kepler::LogLevel::Info, "main",
                               "MoltenVK: " + config.moltenvk_path);
        } else {
            kepler::Log::write(kepler::LogLevel::Warn, "main",
                               "MoltenVK not found beside the binary");
        }
    }

    if (config.shaders_dir.empty()) {
        config.shaders_dir = find_shaders_dir();
        if (!config.shaders_dir.empty()) {
            kepler::Log::write(kepler::LogLevel::Info, "main",
                               "shaders: " + config.shaders_dir);
        }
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
