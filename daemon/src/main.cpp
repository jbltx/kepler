#include "kepler/daemon/daemon.hpp"
#include "kepler/core/log.hpp"

#include <csignal>
#include <cstring>
#include <iostream>
#include <string>

static kepler::daemon::Daemon* g_daemon = nullptr;

static void signal_handler(int signum) {
    if (g_daemon) {
        kepler::Log::write(kepler::LogLevel::Info, "main",
                           std::string("Received signal ") + std::to_string(signum) + ", shutting down...");
        g_daemon->request_shutdown();
    }
}

static void print_usage(const char* program) {
    std::cout << "Usage: " << program << " [options]\n"
              << "\n"
              << "Options:\n"
              << "  --host <addr>         Listen address (default: 127.0.0.1)\n"
              << "  --port <port>         Listen port (default: 9090)\n"
              << "  --max-sessions <n>    Maximum concurrent sessions (default: 32)\n"
              << "  --help                Show this help message\n";
}

int main(int argc, char* argv[]) {
    kepler::daemon::DaemonConfig config;

    // Parse CLI arguments.
    for (int i = 1; i < argc; ++i) {
        std::string arg = argv[i];

        if (arg == "--help" || arg == "-h") {
            print_usage(argv[0]);
            return 0;
        }
        else if (arg == "--host" && i + 1 < argc) {
            config.host = argv[++i];
        }
        else if (arg == "--port" && i + 1 < argc) {
            config.port = static_cast<kepler::u16>(std::stoi(argv[++i]));
        }
        else if (arg == "--max-sessions" && i + 1 < argc) {
            config.max_sessions = static_cast<kepler::u32>(std::stoi(argv[++i]));
        }
        else {
            std::cerr << "Unknown option: " << arg << "\n";
            print_usage(argv[0]);
            return 1;
        }
    }

    // Register signal handlers.
    std::signal(SIGINT, signal_handler);
    std::signal(SIGTERM, signal_handler);

    kepler::Log::write(kepler::LogLevel::Info, "main", "Kepler Engine Daemon starting...");

    kepler::daemon::Daemon daemon;
    g_daemon = &daemon;

    if (!daemon.initialize(config)) {
        kepler::Log::write(kepler::LogLevel::Fatal, "main", "Failed to initialize daemon");
        return 1;
    }

    daemon.run();
    daemon.shutdown();

    g_daemon = nullptr;
    kepler::Log::write(kepler::LogLevel::Info, "main", "Kepler Engine Daemon exited cleanly");
    return 0;
}
