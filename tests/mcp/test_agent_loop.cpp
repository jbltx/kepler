#include <gtest/gtest.h>
#include "kepler/mcp/agent_loop.hpp"
#include "kepler/mcp/mcp_server.hpp"

using namespace kepler::mcp;
using namespace kepler;

class AgentLoopTest : public ::testing::Test {
protected:
    void SetUp() override {
        server_.initialize();
    }
    void TearDown() override {
        server_.shutdown();
    }
    MCPServer server_;
};

TEST_F(AgentLoopTest, NotInitializedByDefault) {
    AgentLoop agent;
    EXPECT_FALSE(agent.is_initialized());
}

TEST_F(AgentLoopTest, Initialize) {
    AgentLoop agent;
    AgentConfig config;
    config.provider = AIProvider::LiteLLM;
    EXPECT_TRUE(agent.initialize(config, &server_.router()));
    EXPECT_TRUE(agent.is_initialized());
    agent.shutdown();
}

TEST_F(AgentLoopTest, InitializeWithNullRouterFails) {
    AgentLoop agent;
    AgentConfig config;
    EXPECT_FALSE(agent.initialize(config, nullptr));
}

TEST_F(AgentLoopTest, DoubleInitializeReturnsFalse) {
    AgentLoop agent;
    AgentConfig config;
    EXPECT_TRUE(agent.initialize(config, &server_.router()));
    EXPECT_FALSE(agent.initialize(config, &server_.router()));
    agent.shutdown();
}

TEST_F(AgentLoopTest, Shutdown) {
    AgentLoop agent;
    AgentConfig config;
    agent.initialize(config, &server_.router());
    agent.shutdown();
    EXPECT_FALSE(agent.is_initialized());
}

TEST_F(AgentLoopTest, ProcessMessage) {
    AgentLoop agent;
    AgentConfig config;
    agent.initialize(config, &server_.router());

    auto result = agent.process_message("Hello, engine!");
    EXPECT_FALSE(result.assistant_message.empty());
    EXPECT_TRUE(result.is_final);
    EXPECT_EQ(agent.iteration_count(), 1u);

    agent.shutdown();
}

TEST_F(AgentLoopTest, ProcessMessageAddsToHistory) {
    AgentLoop agent;
    AgentConfig config;
    agent.initialize(config, &server_.router());

    agent.process_message("Test message");
    // History: system + user + assistant = 3
    EXPECT_EQ(agent.history().size(), 3u);
    EXPECT_EQ(agent.history()[0].role, "system");
    EXPECT_EQ(agent.history()[1].role, "user");
    EXPECT_EQ(agent.history()[2].role, "assistant");

    agent.shutdown();
}

TEST_F(AgentLoopTest, ProcessMessageWhenNotInitialized) {
    AgentLoop agent;
    auto result = agent.process_message("Hello");
    EXPECT_TRUE(result.is_final);
    EXPECT_NE(result.assistant_message.find("not initialized"), std::string::npos);
}

TEST_F(AgentLoopTest, ClearHistory) {
    AgentLoop agent;
    AgentConfig config;
    agent.initialize(config, &server_.router());

    agent.process_message("Message 1");
    agent.clear_history();
    // Should only have system prompt
    EXPECT_EQ(agent.history().size(), 1u);
    EXPECT_EQ(agent.history()[0].role, "system");
    EXPECT_EQ(agent.iteration_count(), 0u);

    agent.shutdown();
}

TEST_F(AgentLoopTest, StepExecutesToolCalls) {
    AgentLoop agent;
    AgentConfig config;
    agent.initialize(config, &server_.router());

    std::vector<AgentToolCall> calls;
    calls.push_back({"call_1", "scene.query", JsonValue(JsonValue::Object{})});

    auto result = agent.step(calls);
    EXPECT_TRUE(result.is_final);
    EXPECT_NE(result.assistant_message.find("1 tool call"), std::string::npos);

    agent.shutdown();
}

TEST_F(AgentLoopTest, ProviderNames) {
    EXPECT_STREQ(ai_provider_name(AIProvider::LiteLLM), "LiteLLM");
    EXPECT_STREQ(ai_provider_name(AIProvider::Claude), "Claude");
    EXPECT_STREQ(ai_provider_name(AIProvider::ChatGPT), "ChatGPT");
}

TEST_F(AgentLoopTest, FormatRequestLiteLLM) {
    AgentLoop agent;
    AgentConfig config;
    config.provider = AIProvider::LiteLLM;
    config.model = "gpt-4";
    agent.initialize(config, &server_.router());

    std::vector<AgentMessage> msgs = {{"user", "hello", "", ""}};
    auto request = agent.format_request(msgs);
    EXPECT_NE(request.find("gpt-4"), std::string::npos);
    EXPECT_NE(request.find("temperature"), std::string::npos);

    agent.shutdown();
}

TEST_F(AgentLoopTest, FormatRequestClaude) {
    AgentLoop agent;
    AgentConfig config;
    config.provider = AIProvider::Claude;
    config.model = "claude-3-opus";
    agent.initialize(config, &server_.router());

    std::vector<AgentMessage> msgs = {{"user", "hello", "", ""}};
    auto request = agent.format_request(msgs);
    EXPECT_NE(request.find("claude-3-opus"), std::string::npos);
    EXPECT_NE(request.find("max_tokens"), std::string::npos);

    agent.shutdown();
}

TEST_F(AgentLoopTest, FormatRequestChatGPT) {
    AgentLoop agent;
    AgentConfig config;
    config.provider = AIProvider::ChatGPT;
    config.model = "gpt-4-turbo";
    agent.initialize(config, &server_.router());

    std::vector<AgentMessage> msgs = {{"user", "hello", "", ""}};
    auto request = agent.format_request(msgs);
    EXPECT_NE(request.find("gpt-4-turbo"), std::string::npos);

    agent.shutdown();
}

TEST_F(AgentLoopTest, GetToolDefinitions) {
    AgentLoop agent;
    AgentConfig config;
    config.provider = AIProvider::LiteLLM;
    agent.initialize(config, &server_.router());

    auto tools = agent.get_tool_definitions();
    EXPECT_GT(tools.size(), 0u);  // Should have engine tools from MCP server

    agent.shutdown();
}

TEST_F(AgentLoopTest, ParseResponse) {
    AgentLoop agent;
    AgentConfig config;
    agent.initialize(config, &server_.router());

    auto result = agent.parse_response("Test response content");
    EXPECT_EQ(result.assistant_message, "Test response content");
    EXPECT_TRUE(result.is_final);

    agent.shutdown();
}
