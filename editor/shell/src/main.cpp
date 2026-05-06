#include "kepler/editor/editor_app.hpp"
#include "kepler/editor/cef_lifecycle.hpp"
#include "kepler/core/log.hpp"

#include <cstdio>
#include <iostream>
#include <string>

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
              << "  --url <url>         Initial URL to load (defaults to JS bridge self-test)\n"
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
        } else if (arg == "--url" && i + 1 < argc) {
            config.cef_initial_url = argv[++i];
        } else {
            std::cerr << "Unknown option: " << arg << "\n";
            print_usage(argv[0]);
            return 1;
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
