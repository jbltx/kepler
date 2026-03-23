#include <gtest/gtest.h>
#include "kepler/mcp/mcp_server.hpp"
#include <algorithm>

using namespace kepler::mcp;

TEST(MCPServer, InitializeRegistersTools) {
    MCPServer server;
    EXPECT_FALSE(server.is_initialized());
    EXPECT_TRUE(server.initialize());
    EXPECT_TRUE(server.is_initialized());
    EXPECT_EQ(server.router().tool_count(), 19u);
}

TEST(MCPServer, DoubleInitializeFails) {
    MCPServer server;
    EXPECT_TRUE(server.initialize());
    EXPECT_FALSE(server.initialize());
}

TEST(MCPServer, ShutdownWorks) {
    MCPServer server;
    server.initialize();
    server.shutdown();
    EXPECT_FALSE(server.is_initialized());
}

TEST(MCPServer, ProcessMessageValidRequest) {
    MCPServer server;
    server.initialize();
    std::string msg = R"({"jsonrpc":"2.0","method":"scene.query","params":{},"id":1})";
    std::string resp_str = server.process_message(msg);
    auto parsed = JsonValue::parse(resp_str);
    ASSERT_TRUE(parsed.has_value());
    EXPECT_EQ((*parsed)["result"]["status"].as_string(), "ok");
    EXPECT_EQ((*parsed)["result"]["tool"].as_string(), "scene.query");
}

TEST(MCPServer, ProcessMessageUnknownMethod) {
    MCPServer server;
    server.initialize();
    std::string msg = R"({"jsonrpc":"2.0","method":"unknown","id":1})";
    std::string resp_str = server.process_message(msg);
    auto parsed = JsonValue::parse(resp_str);
    ASSERT_TRUE(parsed.has_value());
    EXPECT_TRUE((*parsed)["error"].is_object());
    EXPECT_EQ((*parsed)["error"]["code"].as_int(), -32601);
}

TEST(MCPServer, ProcessMessageInvalidJson) {
    MCPServer server;
    server.initialize();
    std::string resp_str = server.process_message("not json at all");
    auto parsed = JsonValue::parse(resp_str);
    ASSERT_TRUE(parsed.has_value());
    EXPECT_TRUE((*parsed)["error"].is_object());
    EXPECT_EQ((*parsed)["error"]["code"].as_int(), -32700);
}

TEST(MCPServer, AllExpectedToolsRegistered) {
    MCPServer server;
    server.initialize();
    auto& router = server.router();

    std::vector<std::string> expected = {
        "scene.query", "scene.spawn", "scene.modify_transform", "scene.destroy",
        "asset.create", "asset.import", "asset.list",
        "ugas.create_attribute_set", "ugas.define_effect", "ugas.construct_ability",
        "collab.lock_request", "collab.lock_release", "collab.vcs_commit",
        "sim.start", "sim.inject_input", "sim.assert_state",
        "vs.create_graph", "vs.add_node", "vs.connect"
    };

    for (auto& name : expected) {
        EXPECT_TRUE(router.has_method(name)) << "Missing tool: " << name;
    }
    EXPECT_EQ(router.tool_count(), expected.size());
}

TEST(MCPServer, ToolCategories) {
    MCPServer server;
    server.initialize();
    auto& router = server.router();
    EXPECT_EQ(router.tools_in_category("scene").size(), 4u);
    EXPECT_EQ(router.tools_in_category("asset").size(), 3u);
    EXPECT_EQ(router.tools_in_category("ugas").size(), 3u);
    EXPECT_EQ(router.tools_in_category("collab").size(), 3u);
    EXPECT_EQ(router.tools_in_category("sim").size(), 3u);
    EXPECT_EQ(router.tools_in_category("vs").size(), 3u);
}
