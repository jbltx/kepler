#pragma once
#include "kepler/mcp/json_rpc.hpp"
#include <functional>

namespace kepler::mcp {

/// Handler function signature: takes params, returns result or throws.
using CommandHandler = std::function<JsonValue(const JsonValue& params)>;

/// Descriptor for a registered MCP tool.
struct ToolDescriptor {
    std::string name;
    std::string description;
    std::string category;
    CommandHandler handler;
};

/// Routes JSON-RPC methods to registered command handlers.
class CommandRouter {
public:
    /// Register a tool/command handler.
    void register_tool(const ToolDescriptor& tool);

    /// Process a JSON-RPC request and return a response.
    JsonRpcResponse process(const JsonRpcRequest& request);

    /// Check if a method is registered.
    bool has_method(const std::string& method) const;

    /// Get all registered tool names.
    std::vector<std::string> all_tools() const;

    /// Get all tools in a specific category.
    std::vector<std::string> tools_in_category(const std::string& category) const;

    /// Get tool descriptors.
    std::optional<ToolDescriptor> get_tool(const std::string& name) const;

    std::size_t tool_count() const { return tools_.size(); }

private:
    std::unordered_map<std::string, ToolDescriptor> tools_;
};

} // namespace kepler::mcp
