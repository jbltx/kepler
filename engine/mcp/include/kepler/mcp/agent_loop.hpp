#pragma once

#include "kepler/core/types.hpp"
#include "kepler/core/log.hpp"
#include "kepler/mcp/json_rpc.hpp"
#include "kepler/mcp/command_router.hpp"

#include <functional>
#include <optional>
#include <string>
#include <vector>

namespace kepler::mcp {

/// Supported AI provider protocols.
enum class AIProvider : u8 {
    LiteLLM,
    Claude,
    ChatGPT
};

/// Returns the provider name as a string.
[[nodiscard]] inline const char* ai_provider_name(AIProvider provider) {
    switch (provider) {
        case AIProvider::LiteLLM: return "LiteLLM";
        case AIProvider::Claude:  return "Claude";
        case AIProvider::ChatGPT: return "ChatGPT";
    }
    return "Unknown";
}

/// A message in the conversation history.
struct AgentMessage {
    std::string role;       // "system", "user", "assistant", "tool"
    std::string content;
    std::string tool_call_id;  // For tool responses
    std::string tool_name;     // For tool calls
};

/// A tool call requested by the AI.
struct AgentToolCall {
    std::string id;
    std::string name;
    JsonValue arguments;
};

/// Result of processing an AI response.
struct AgentStepResult {
    std::string assistant_message;
    std::vector<AgentToolCall> tool_calls;
    bool is_final = false;  // True when no more tool calls needed
};

/// Configuration for the AI agent.
struct AgentConfig {
    AIProvider provider = AIProvider::LiteLLM;
    std::string model = "gpt-4";
    std::string api_endpoint;
    std::string api_key;
    std::string system_prompt = "You are a game engine AI assistant. "
        "You can use tools to interact with the engine.";
    u32 max_iterations = 10;
    f32 temperature = 0.7f;
};

/// AI Agent that supports an iterative tool-use loop.
/// Processes user messages, delegates tool calls to the MCP CommandRouter,
/// and feeds results back until the AI produces a final answer.
///
/// Supports LiteLLM, Claude, and ChatGPT protocols.
class AgentLoop {
public:
    /// Initialize the agent with a config and command router for tool execution.
    bool initialize(const AgentConfig& config, CommandRouter* router);

    /// Shut down the agent.
    void shutdown();

    /// Process a user message through the agent loop.
    /// Returns the final assistant response after all tool calls are resolved.
    AgentStepResult process_message(const std::string& user_message);

    /// Execute a single step: process tool calls and produce the next response.
    /// This is the core of the tool-use feedback loop.
    AgentStepResult step(const std::vector<AgentToolCall>& pending_tool_calls);

    /// Format a request for the configured AI provider (stub).
    [[nodiscard]] std::string format_request(const std::vector<AgentMessage>& messages) const;

    /// Parse a response from the configured AI provider (stub).
    [[nodiscard]] AgentStepResult parse_response(const std::string& response) const;

    /// Get the conversation history.
    [[nodiscard]] const std::vector<AgentMessage>& history() const { return history_; }

    /// Clear the conversation history.
    void clear_history();

    /// Get the number of tool-use iterations performed.
    [[nodiscard]] u32 iteration_count() const { return iteration_count_; }

    [[nodiscard]] bool is_initialized() const { return initialized_; }
    [[nodiscard]] const AgentConfig& config() const { return config_; }

    /// Get available tools formatted for the AI provider.
    [[nodiscard]] std::vector<JsonValue> get_tool_definitions() const;

private:
    AgentConfig config_;
    CommandRouter* router_ = nullptr;
    std::vector<AgentMessage> history_;
    bool initialized_ = false;
    u32 iteration_count_ = 0;

    /// Execute tool calls using the command router.
    std::vector<AgentMessage> execute_tool_calls(const std::vector<AgentToolCall>& calls);
};

} // namespace kepler::mcp
