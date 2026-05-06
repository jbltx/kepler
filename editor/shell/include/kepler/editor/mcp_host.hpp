#pragma once

#include "kepler/mcp/mcp_server.hpp"

#include <mutex>
#include <string>

namespace kepler::editor {

/// Owns the in-process MCPServer for the editor shell.
///
/// All `process` calls are serialized via an internal mutex so the JS bridge
/// (which runs on CEF's UI thread) can safely dispatch into the engine while
/// the main loop ticks on another thread.
class MCPHost {
public:
    MCPHost() = default;
    ~MCPHost();

    MCPHost(const MCPHost&) = delete;
    MCPHost& operator=(const MCPHost&) = delete;

    bool initialize();
    void shutdown();

    /// Dispatch a JSON-RPC message to the underlying MCPServer.
    /// Returns the JSON-RPC response (or a JSON-RPC error envelope on failure).
    std::string process(const std::string& json_rpc_msg);

    [[nodiscard]] bool is_initialized() const { return initialized_; }

    /// Build a JSON-RPC error envelope without invoking the server. Useful
    /// when the bridge needs to reject malformed requests synchronously.
    static std::string make_error(const std::string& id_json, int code,
                                  const std::string& message);

private:
    bool initialized_ = false;
    std::mutex mutex_;
    mcp::MCPServer server_;
};

} // namespace kepler::editor
