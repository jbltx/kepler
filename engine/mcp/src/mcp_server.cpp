#include "kepler/mcp/mcp_server.hpp"

namespace kepler::mcp {

bool MCPServer::initialize(const MCPServerConfig& config) {
    if (initialized_) return false;
    config_ = config;
    register_engine_tools();
    initialized_ = true;
    return true;
}

void MCPServer::shutdown() {
    initialized_ = false;
}

std::string MCPServer::process_message(const std::string& message) {
    auto req = JsonRpcRequest::from_json(message);
    if (!req) {
        auto resp = JsonRpcResponse::error_response(
            JsonValue(nullptr), JsonRpcError::ParseError, "Parse error");
        return resp.to_json();
    }
    return router_.process(*req).to_json();
}

void MCPServer::register_engine_tools() {
    struct ToolDef {
        const char* name;
        const char* description;
        const char* category;
    };

    static const ToolDef tool_defs[] = {
        {"scene.query",            "Query scene entities",          "scene"},
        {"scene.spawn",            "Spawn a scene entity",          "scene"},
        {"scene.modify_transform", "Modify entity transform",       "scene"},
        {"scene.destroy",          "Destroy a scene entity",        "scene"},

        {"asset.create",           "Create a new asset",            "asset"},
        {"asset.import",           "Import an external asset",      "asset"},
        {"asset.list",             "List available assets",         "asset"},

        {"ugas.create_attribute_set", "Create a UGAS attribute set", "ugas"},
        {"ugas.define_effect",        "Define a UGAS effect",        "ugas"},
        {"ugas.construct_ability",    "Construct a UGAS ability",    "ugas"},

        {"collab.lock_request",    "Request a collaboration lock",  "collab"},
        {"collab.lock_release",    "Release a collaboration lock",  "collab"},
        {"collab.vcs_commit",      "Commit to version control",     "collab"},

        {"sim.start",             "Start a simulation",             "sim"},
        {"sim.inject_input",      "Inject input into simulation",   "sim"},
        {"sim.assert_state",      "Assert simulation state",        "sim"},

        {"vs.create_graph",       "Create a visual script graph",   "vs"},
        {"vs.add_node",           "Add a node to visual script",    "vs"},
        {"vs.connect",            "Connect visual script nodes",    "vs"},
    };

    for (auto& def : tool_defs) {
        std::string tool_name = def.name;
        router_.register_tool(ToolDescriptor{
            tool_name,
            def.description,
            def.category,
            [tool_name](const JsonValue& /*params*/) -> JsonValue {
                return JsonValue(JsonValue::Object{
                    {"status", JsonValue("ok")},
                    {"tool", JsonValue(tool_name)}
                });
            }
        });
    }
}

} // namespace kepler::mcp
