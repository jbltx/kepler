#pragma once

#include "kepler/daemon/daemon_config.hpp"

#include <functional>
#include <memory>
#include <string>

namespace ix {
class WebSocketServer;
}

namespace kepler::daemon {

/// Callback types for WebSocket events.
using OnMessageCallback = std::function<std::string(const std::string& message)>;
using OnConnectionCallback = std::function<void(const std::string& client_id)>;

/// Thin wrapper around IXWebSocket server.
class WebSocketServer {
public:
    WebSocketServer();
    ~WebSocketServer();

    WebSocketServer(const WebSocketServer&) = delete;
    WebSocketServer& operator=(const WebSocketServer&) = delete;

    /// Start listening on the configured host and port.
    bool start(const DaemonConfig& config);

    /// Stop the server and close all connections.
    void stop();

    /// Set callback for incoming messages. The callback receives the message
    /// and returns the response to send back.
    void set_on_message(OnMessageCallback callback);

    /// Set callback for new client connections.
    void set_on_connect(OnConnectionCallback callback);

    /// Set callback for client disconnections.
    void set_on_disconnect(OnConnectionCallback callback);

    [[nodiscard]] bool is_running() const { return running_; }

private:
    std::unique_ptr<ix::WebSocketServer> server_;
    OnMessageCallback on_message_;
    OnConnectionCallback on_connect_;
    OnConnectionCallback on_disconnect_;
    bool running_ = false;
};

} // namespace kepler::daemon
