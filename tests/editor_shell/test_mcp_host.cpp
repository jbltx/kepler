#include <gtest/gtest.h>
#include "kepler/editor/mcp_host.hpp"
#include "kepler/mcp/json_rpc.hpp"

using kepler::editor::MCPHost;
using kepler::mcp::JsonValue;

TEST(MCPHostTest, InitializeShutdown) {
    MCPHost host;
    EXPECT_FALSE(host.is_initialized());
    EXPECT_TRUE(host.initialize());
    EXPECT_TRUE(host.is_initialized());
    host.shutdown();
    EXPECT_FALSE(host.is_initialized());
}

TEST(MCPHostTest, ProcessSceneQueryRoundTrip) {
    MCPHost host;
    ASSERT_TRUE(host.initialize());

    const std::string req =
        R"({"jsonrpc":"2.0","method":"scene.query","params":{},"id":1})";
    std::string resp = host.process(req);

    auto parsed = JsonValue::parse(resp);
    ASSERT_TRUE(parsed.has_value());
    // Successful round trip: no error field, id echoed.
    EXPECT_FALSE((*parsed)["error"].is_object());
    EXPECT_EQ((*parsed)["id"].as_int(), 1);
}

TEST(MCPHostTest, ProcessBeforeInitErrors) {
    MCPHost host;
    std::string resp = host.process(R"({"jsonrpc":"2.0","method":"x","id":1})");

    auto parsed = JsonValue::parse(resp);
    ASSERT_TRUE(parsed.has_value());
    EXPECT_TRUE((*parsed)["error"].is_object());
}

TEST(MCPHostTest, MakeErrorShape) {
    std::string err = MCPHost::make_error("42", -32600, "bad request");
    auto parsed = JsonValue::parse(err);
    ASSERT_TRUE(parsed.has_value());
    EXPECT_EQ((*parsed)["error"]["code"].as_int(), -32600);
    EXPECT_EQ((*parsed)["error"]["message"].as_string(), "bad request");
}
