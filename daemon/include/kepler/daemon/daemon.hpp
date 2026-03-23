#pragma once

#include "kepler/daemon/daemon_config.hpp"
#include "kepler/daemon/session_manager.hpp"
#include "kepler/daemon/message_dispatcher.hpp"
#include "kepler/daemon/websocket_server.hpp"

#include <atomic>

namespace kepler::daemon {

/// Top-level orchestrator for the engine daemon.
///
/// Owns the SessionManager, WebSocketServer, and MessageDispatcher.
/// Wires WebSocket callbacks to the dispatcher for message routing.
class Daemon {
public:
    Daemon();
    ~Daemon();

    Daemon(const Daemon&) = delete;
    Daemon& operator=(const Daemon&) = delete;

    /// Initialize the daemon with the given configuration.
    bool initialize(const DaemonConfig& config);

    /// Run the daemon (blocks until request_shutdown is called).
    void run();

    /// Request a graceful shutdown from another thread or signal handler.
    void request_shutdown();

    /// Shut down all subsystems.
    void shutdown();

    [[nodiscard]] bool is_running() const { return running_.load(); }

private:
    DaemonConfig config_;
    SessionManager session_manager_;
    std::unique_ptr<MessageDispatcher> dispatcher_;
    WebSocketServer server_;
    std::atomic<bool> running_{false};
};

} // namespace kepler::daemon
