#include "kepler/cook/cook.hpp"
#include "kepler/core/log.hpp"

#include <cstdio>
#include <iostream>
#include <string>

static void print_usage(const char* program) {
    std::cout << "Usage: " << program << " --project <path> [options]\n"
              << "\n"
              << "Options:\n"
              << "  --project <path>   Directory containing kepler.yaml (required)\n"
              << "  --output  <path>   Output dir; default <project>/.kepler/cooked\n"
              << "  --glslang <path>   Override the embedded glslang-standalone path\n"
              << "  --force            Re-cook everything, ignoring the manifest\n"
              << "  --help             Show this help\n";
}

int main(int argc, char* argv[]) {
    std::setvbuf(stdout, nullptr, _IOLBF, 0);
    std::setvbuf(stderr, nullptr, _IOLBF, 0);

    kepler::cook::CookOptions opts;
    for (int i = 1; i < argc; ++i) {
        std::string a = argv[i];
        if (a == "--help" || a == "-h") { print_usage(argv[0]); return 0; }
        else if (a == "--project" && i + 1 < argc) opts.project_root      = argv[++i];
        else if (a == "--output"  && i + 1 < argc) opts.output_dir        = argv[++i];
        else if (a == "--glslang" && i + 1 < argc) opts.glslang_executable = argv[++i];
        else if (a == "--force")                   opts.force = true;
        else { std::cerr << "Unknown option: " << a << "\n"; print_usage(argv[0]); return 1; }
    }

    if (opts.project_root.empty()) {
        std::cerr << "Error: --project is required\n";
        print_usage(argv[0]);
        return 1;
    }

    auto result = kepler::cook::cook(opts);
    if (!result) {
        kepler::Log::write(kepler::LogLevel::Fatal, "main", "cook failed");
        return 1;
    }
    return 0;
}
