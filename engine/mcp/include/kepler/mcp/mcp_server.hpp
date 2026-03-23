#pragma once
#include "kepler/mcp/command_router.hpp"

namespace kepler::mcp {

/// Configuration for the MCP server.
struct MCPServerConfig {
    std::string host = "127.0.0.1";
    u16 port = 9090;
};

/// The MCP server manages the command router and registers
/// all engine tools. In this foundation, it does not actually
/// open a network socket — it provides a process_message() method
/// that can be called by a WebSocket layer.
class MCPServer {
public:
    /// Initialize the server and register all engine tools.
    bool initialize(const MCPServerConfig& config = {});

    /// Shut down the server.
    void shutdown();

    /// Process a raw JSON-RPC message string and return the response string.
    std::string process_message(const std::string& message);

    /// Get access to the command router for direct tool registration.
    CommandRouter& router() { return router_; }
    const CommandRouter& router() const { return router_; }

    bool is_initialized() const { return initialized_; }

private:
    CommandRouter router_;
    MCPServerConfig config_;
    bool initialized_ = false;

    /// Register all built-in engine tools.
    void register_engine_tools();
};

} // namespace kepler::mcp
