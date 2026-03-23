#include "kepler/mcp/command_router.hpp"
#include <stdexcept>

namespace kepler::mcp {

void CommandRouter::register_tool(const ToolDescriptor& tool) {
    tools_[tool.name] = tool;
}

JsonRpcResponse CommandRouter::process(const JsonRpcRequest& request) {
    auto it = tools_.find(request.method);
    if (it == tools_.end()) {
        return JsonRpcResponse::error_response(
            request.id, JsonRpcError::MethodNotFound,
            "Method not found: " + request.method);
    }

    try {
        auto result = it->second.handler(request.params);
        return JsonRpcResponse::success(request.id, result);
    } catch (const std::exception& e) {
        return JsonRpcResponse::error_response(
            request.id, JsonRpcError::InternalError, e.what());
    }
}

bool CommandRouter::has_method(const std::string& method) const {
    return tools_.find(method) != tools_.end();
}

std::vector<std::string> CommandRouter::all_tools() const {
    std::vector<std::string> names;
    names.reserve(tools_.size());
    for (auto& [name, _] : tools_) {
        names.push_back(name);
    }
    return names;
}

std::vector<std::string> CommandRouter::tools_in_category(const std::string& category) const {
    std::vector<std::string> names;
    for (auto& [name, tool] : tools_) {
        if (tool.category == category) {
            names.push_back(name);
        }
    }
    return names;
}

std::optional<ToolDescriptor> CommandRouter::get_tool(const std::string& name) const {
    auto it = tools_.find(name);
    if (it == tools_.end()) return std::nullopt;
    return it->second;
}

} // namespace kepler::mcp
