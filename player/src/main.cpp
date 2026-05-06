#include "kepler/player/player_app.hpp"
#include "kepler/core/log.hpp"

#include <iostream>
#include <string>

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
