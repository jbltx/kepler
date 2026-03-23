#include "kepler/daemon/daemon.hpp"
#include "kepler/core/log.hpp"

#include <chrono>
#include <thread>

namespace kepler::daemon {

Daemon::Daemon() = default;

Daemon::~Daemon() {
    if (running_.load()) {
        shutdown();
    }
}

bool Daemon::initialize(const DaemonConfig& config) {
    config_ = config;

    // Create the message dispatcher wired to the session manager.
    dispatcher_ = std::make_unique<MessageDispatcher>(session_manager_);

    // Wire WebSocket callbacks.
    server_.set_on_message([this](const std::string& message) -> std::string {
        return dispatcher_->dispatch(message);
    });

    server_.set_on_connect([](const std::string& client_id) {
        Log::write(LogLevel::Info, "Daemon", "Editor connected: " + client_id);
    });

    server_.set_on_disconnect([](const std::string& client_id) {
        Log::write(LogLevel::Info, "Daemon", "Editor disconnected: " + client_id);
    });

    // Start the WebSocket server.
    if (!server_.start(config_)) {
        Log::write(LogLevel::Error, "Daemon", "Failed to start WebSocket server");
        return false;
    }

    Log::write(LogLevel::Info, "Daemon",
               "Initialized on ws://" + config_.host + ":" + std::to_string(config_.port));
    return true;
}

void Daemon::run() {
    running_.store(true);
    Log::write(LogLevel::Info, "Daemon", "Running — waiting for connections...");

    while (running_.load()) {
        std::this_thread::sleep_for(std::chrono::milliseconds(100));
    }
}

void Daemon::request_shutdown() {
    running_.store(false);
}

void Daemon::shutdown() {
    running_.store(false);
    server_.stop();

    // Destroy all sessions.
    for (const auto& id : session_manager_.all_session_ids()) {
        session_manager_.destroy_session(id);
    }

    dispatcher_.reset();
    Log::write(LogLevel::Info, "Daemon", "Shutdown complete");
}

} // namespace kepler::daemon
