#include "kepler/daemon/websocket_server.hpp"
#include "kepler/core/log.hpp"

#include <ixwebsocket/IXWebSocketServer.h>

namespace kepler::daemon {

WebSocketServer::WebSocketServer() = default;

WebSocketServer::~WebSocketServer() {
    if (running_) {
        stop();
    }
}

bool WebSocketServer::start(const DaemonConfig& config) {
    if (running_) {
        Log::write(LogLevel::Warn, "WebSocketServer", "Server already running");
        return false;
    }

    server_ = std::make_unique<ix::WebSocketServer>(config.port, config.host);

    server_->setOnClientMessageCallback(
        [this](std::shared_ptr<ix::ConnectionState> state,
               ix::WebSocket& ws,
               const ix::WebSocketMessagePtr& msg) {

            if (msg->type == ix::WebSocketMessageType::Open) {
                std::string client_id = state->getId();
                Log::write(LogLevel::Info, "WebSocketServer",
                           "Client connected: " + client_id);
                if (on_connect_) {
                    on_connect_(client_id);
                }
            }
            else if (msg->type == ix::WebSocketMessageType::Close) {
                std::string client_id = state->getId();
                Log::write(LogLevel::Info, "WebSocketServer",
                           "Client disconnected: " + client_id);
                if (on_disconnect_) {
                    on_disconnect_(client_id);
                }
            }
            else if (msg->type == ix::WebSocketMessageType::Message) {
                if (on_message_) {
                    std::string response = on_message_(msg->str);
                    if (!response.empty()) {
                        ws.send(response);
                    }
                }
            }
            else if (msg->type == ix::WebSocketMessageType::Error) {
                Log::write(LogLevel::Error, "WebSocketServer",
                           "WebSocket error: " + msg->errorInfo.reason);
            }
        });

    auto result = server_->listen();
    if (!result.first) {
        Log::write(LogLevel::Error, "WebSocketServer",
                   "Failed to listen: " + result.second);
        server_.reset();
        return false;
    }

    server_->start();
    running_ = true;

    Log::write(LogLevel::Info, "WebSocketServer",
               "Listening on ws://" + config.host + ":" + std::to_string(config.port));
    return true;
}

void WebSocketServer::stop() {
    if (!running_) {
        return;
    }

    server_->stop();
    server_.reset();
    running_ = false;

    Log::write(LogLevel::Info, "WebSocketServer", "Server stopped");
}

void WebSocketServer::set_on_message(OnMessageCallback callback) {
    on_message_ = std::move(callback);
}

void WebSocketServer::set_on_connect(OnConnectionCallback callback) {
    on_connect_ = std::move(callback);
}

void WebSocketServer::set_on_disconnect(OnConnectionCallback callback) {
    on_disconnect_ = std::move(callback);
}

} // namespace kepler::daemon
