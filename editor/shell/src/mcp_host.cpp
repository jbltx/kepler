#include "kepler/editor/mcp_host.hpp"
#include "kepler/core/log.hpp"

namespace kepler::editor {

MCPHost::~MCPHost() {
    if (initialized_) {
        shutdown();
    }
}

bool MCPHost::initialize() {
    std::scoped_lock lock(mutex_);
    if (initialized_) return false;
    mcp::MCPServerConfig cfg;
    if (!server_.initialize(cfg)) {
        Log::write(LogLevel::Error, "MCPHost", "MCPServer initialize failed");
        return false;
    }
    initialized_ = true;
    Log::write(LogLevel::Info, "MCPHost", "in-process MCP server ready");
    return true;
}

void MCPHost::shutdown() {
    std::scoped_lock lock(mutex_);
    if (!initialized_) return;
    server_.shutdown();
    initialized_ = false;
}

std::string MCPHost::process(const std::string& json_rpc_msg) {
    std::scoped_lock lock(mutex_);
    if (!initialized_) {
        return make_error("null", -32603, "MCP host not initialized");
    }
    return server_.process_message(json_rpc_msg);
}

std::string MCPHost::make_error(const std::string& id_json, int code,
                                const std::string& message) {
    return R"({"jsonrpc":"2.0","error":{"code":)" + std::to_string(code) +
           R"(,"message":")" + message + R"("},"id":)" + id_json + "}";
}

} // namespace kepler::editor
