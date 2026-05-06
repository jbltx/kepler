#include "kepler/player/player_app.hpp"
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

std::string find_moltenvk() {
    namespace fs = std::filesystem;
    fs::path exe_dir = executable_dir();
    if (exe_dir.empty()) return {};
    const std::array<fs::path, 2> candidates = {
        exe_dir / "libMoltenVK.dylib",
        exe_dir / ".." / "Frameworks" / "libMoltenVK.dylib",
    };
    for (const auto& c : candidates) {
        std::error_code ec;
        auto canon = fs::canonical(c, ec);
        if (!ec && fs::exists(canon)) return canon.string();
    }
    return {};
}

std::string find_shaders_dir() {
    namespace fs = std::filesystem;
    fs::path exe_dir = executable_dir();
    if (exe_dir.empty()) return {};
    const std::array<fs::path, 2> candidates = {
        exe_dir / "shaders",
        exe_dir / ".." / "Resources" / "shaders",
    };
    for (const auto& c : candidates) {
        std::error_code ec;
        auto canon = fs::canonical(c, ec);
        if (!ec && fs::exists(canon / "triangle.vert.spv")) return canon.string();
    }
    return {};
}

} // namespace

static void print_usage(const char* program) {
    std::cout << "Usage: " << program << " [options]\n"
              << "\n"
              << "Options:\n"
              << "  --project <name>   Project name shown in the title bar\n"
              << "  --width  <px>      Window width  (default: 1600)\n"
              << "  --height <px>      Window height (default: 900)\n"
              << "  --scene  <path>    Cooked scene file to load (Phase 5+)\n"
              << "  --headless         Run without opening an SDL window\n"
              << "  --ticks <n>        Run N ticks then exit (debugging)\n"
              << "  --help             Show this help message\n";
}

int main(int argc, char* argv[]) {
    std::setvbuf(stdout, nullptr, _IOLBF, 0);
    std::setvbuf(stderr, nullptr, _IOLBF, 0);

    kepler::player::PlayerAppConfig config;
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
        } else if (arg == "--scene" && i + 1 < argc) {
            config.scene_path = argv[++i];
        } else if (arg == "--headless") {
            config.headless = true;
        } else if (arg == "--ticks" && i + 1 < argc) {
            finite_ticks = std::stoi(argv[++i]);
        } else {
            std::cerr << "Unknown option: " << arg << "\n";
            print_usage(argv[0]);
            return 1;
        }
    }

    if (config.moltenvk_path.empty()) {
        config.moltenvk_path = find_moltenvk();
        if (!config.moltenvk_path.empty()) {
            kepler::Log::write(kepler::LogLevel::Info, "main",
                               "MoltenVK: " + config.moltenvk_path);
        }
    }
    if (config.shaders_dir.empty()) {
        config.shaders_dir = find_shaders_dir();
        if (!config.shaders_dir.empty()) {
            kepler::Log::write(kepler::LogLevel::Info, "main",
                               "shaders: " + config.shaders_dir);
        }
    }

    kepler::player::PlayerApp app;
    if (!app.initialize(config)) {
        kepler::Log::write(kepler::LogLevel::Fatal, "main", "PlayerApp initialize failed");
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
