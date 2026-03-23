#include <gtest/gtest.h>
#include "kepler/daemon/message_dispatcher.hpp"
#include "kepler/mcp/json_rpc.hpp"

using namespace kepler::daemon;
using namespace kepler::mcp;

class MessageDispatcherTest : public ::testing::Test {
protected:
    SessionManager manager;
    std::unique_ptr<MessageDispatcher> dispatcher;

    void SetUp() override {
        dispatcher = std::make_unique<MessageDispatcher>(manager);
    }
};

TEST_F(MessageDispatcherTest, SessionOpen) {
    std::string msg = R"({"jsonrpc":"2.0","method":"session.open","params":{"project_path":"/tmp/test"},"id":1})";
    std::string response = dispatcher->dispatch(msg);

    auto parsed = JsonValue::parse(response);
    ASSERT_TRUE(parsed.has_value());
    EXPECT_FALSE((*parsed)["error"].is_object());

    auto result = (*parsed)["result"];
    EXPECT_TRUE(result["session_id"].is_string());
    EXPECT_EQ(result["project_path"].as_string(), "/tmp/test");
    EXPECT_EQ(manager.session_count(), 1u);
}

TEST_F(MessageDispatcherTest, SessionClose) {
    // First open a session.
    std::string open_msg = R"({"jsonrpc":"2.0","method":"session.open","params":{"project_path":"/tmp/close-test"},"id":1})";
    std::string open_resp = dispatcher->dispatch(open_msg);
    auto open_parsed = JsonValue::parse(open_resp);
    std::string session_id = (*open_parsed)["result"]["session_id"].as_string();

    // Now close it.
    std::string close_msg = R"({"jsonrpc":"2.0","method":"session.close","params":{"session_id":")" +
                            session_id + R"("},"id":2})";
    std::string close_resp = dispatcher->dispatch(close_msg);
    auto close_parsed = JsonValue::parse(close_resp);
    ASSERT_TRUE(close_parsed.has_value());
    EXPECT_EQ((*close_parsed)["result"]["status"].as_string(), "closed");
    EXPECT_EQ(manager.session_count(), 0u);
}

TEST_F(MessageDispatcherTest, SessionList) {
    // Create two sessions.
    dispatcher->dispatch(R"({"jsonrpc":"2.0","method":"session.open","params":{"project_path":"/tmp/p1"},"id":1})");
    dispatcher->dispatch(R"({"jsonrpc":"2.0","method":"session.open","params":{"project_path":"/tmp/p2"},"id":2})");

    std::string list_msg = R"({"jsonrpc":"2.0","method":"session.list","params":{},"id":3})";
    std::string list_resp = dispatcher->dispatch(list_msg);
    auto parsed = JsonValue::parse(list_resp);
    ASSERT_TRUE(parsed.has_value());

    auto sessions = (*parsed)["result"]["sessions"];
    EXPECT_TRUE(sessions.is_array());
    EXPECT_EQ(sessions.as_array().size(), 2u);
}

TEST_F(MessageDispatcherTest, SessionOpenMissingProjectPath) {
    std::string msg = R"({"jsonrpc":"2.0","method":"session.open","params":{},"id":1})";
    std::string response = dispatcher->dispatch(msg);

    auto parsed = JsonValue::parse(response);
    ASSERT_TRUE(parsed.has_value());
    EXPECT_TRUE((*parsed)["error"].is_object());
}

TEST_F(MessageDispatcherTest, CloseNonexistentSession) {
    std::string msg = R"({"jsonrpc":"2.0","method":"session.close","params":{"session_id":"nonexistent"},"id":1})";
    std::string response = dispatcher->dispatch(msg);

    auto parsed = JsonValue::parse(response);
    ASSERT_TRUE(parsed.has_value());
    EXPECT_TRUE((*parsed)["error"].is_object());
}

TEST_F(MessageDispatcherTest, ForwardToSessionMCP) {
    // Open a session.
    std::string open_msg = R"({"jsonrpc":"2.0","method":"session.open","params":{"project_path":"/tmp/fwd"},"id":1})";
    std::string open_resp = dispatcher->dispatch(open_msg);
    auto open_parsed = JsonValue::parse(open_resp);
    std::string session_id = (*open_parsed)["result"]["session_id"].as_string();

    // Forward a tool call to the session's MCP server.
    std::string tool_msg = R"({"jsonrpc":"2.0","method":"scene.query","params":{"session_id":")" +
                           session_id + R"("},"id":2})";
    std::string tool_resp = dispatcher->dispatch(tool_msg);
    auto tool_parsed = JsonValue::parse(tool_resp);
    ASSERT_TRUE(tool_parsed.has_value());
    // The MCP server should process the request (even if it returns a stub result).
    EXPECT_FALSE(tool_resp.empty());
}

TEST_F(MessageDispatcherTest, ToolCallMissingSessionId) {
    std::string msg = R"({"jsonrpc":"2.0","method":"scene.query","params":{},"id":1})";
    std::string response = dispatcher->dispatch(msg);

    auto parsed = JsonValue::parse(response);
    ASSERT_TRUE(parsed.has_value());
    EXPECT_TRUE((*parsed)["error"].is_object());
}

TEST_F(MessageDispatcherTest, ParseError) {
    std::string response = dispatcher->dispatch("not valid json");

    auto parsed = JsonValue::parse(response);
    ASSERT_TRUE(parsed.has_value());
    EXPECT_TRUE((*parsed)["error"].is_object());
}

TEST_F(MessageDispatcherTest, ViewportResizeNonexistentSession) {
    std::string msg = R"({"jsonrpc":"2.0","method":"viewport.resize","params":{"session_id":"bad","bounds":{"x":0,"y":0,"width":800,"height":600}},"id":1})";
    std::string response = dispatcher->dispatch(msg);

    auto parsed = JsonValue::parse(response);
    ASSERT_TRUE(parsed.has_value());
    EXPECT_TRUE((*parsed)["error"].is_object());
}

TEST_F(MessageDispatcherTest, ViewportDetachNonexistentSession) {
    std::string msg = R"({"jsonrpc":"2.0","method":"viewport.detach","params":{"session_id":"bad"},"id":1})";
    std::string response = dispatcher->dispatch(msg);

    auto parsed = JsonValue::parse(response);
    ASSERT_TRUE(parsed.has_value());
    EXPECT_TRUE((*parsed)["error"].is_object());
}
