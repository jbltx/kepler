#include "kepler/mcp/agent_loop.hpp"

namespace kepler::mcp {

bool AgentLoop::initialize(const AgentConfig& config, CommandRouter* router) {
    if (initialized_) return false;
    if (!router) return false;

    config_ = config;
    router_ = router;
    initialized_ = true;
    iteration_count_ = 0;

    // Add system prompt to history
    history_.push_back({
        "system",
        config_.system_prompt,
        "",
        ""
    });

    Log::write(LogLevel::Info, "AgentLoop",
        std::string("Agent initialized with provider: ") + ai_provider_name(config.provider) +
        " model: " + config.model);
    return true;
}

void AgentLoop::shutdown() {
    if (!initialized_) return;
    initialized_ = false;
    router_ = nullptr;
    history_.clear();
    iteration_count_ = 0;
    Log::write(LogLevel::Info, "AgentLoop", "Agent shut down");
}

AgentStepResult AgentLoop::process_message(const std::string& user_message) {
    if (!initialized_) {
        return {"Agent not initialized", {}, true};
    }

    // Add user message to history
    history_.push_back({"user", user_message, "", ""});

    // In a real implementation, this would:
    // 1. Send conversation history to the AI provider
    // 2. Get back a response which may include tool calls
    // 3. Execute tool calls and feed results back
    // 4. Repeat until the AI produces a final answer

    // Stub: simulate a tool-use loop by checking if the message
    // mentions any registered tool categories
    AgentStepResult result;
    result.assistant_message = "I received your message: \"" + user_message + "\". ";

    auto tools = router_->all_tools();
    if (!tools.empty()) {
        result.assistant_message += "I have access to " +
            std::to_string(tools.size()) + " engine tools.";
    }

    result.is_final = true;
    ++iteration_count_;

    // Add assistant response to history
    history_.push_back({"assistant", result.assistant_message, "", ""});

    Log::write(LogLevel::Debug, "AgentLoop",
        "Processed message (iteration " + std::to_string(iteration_count_) + ")");

    return result;
}

AgentStepResult AgentLoop::step(const std::vector<AgentToolCall>& pending_tool_calls) {
    if (!initialized_) {
        return {"Agent not initialized", {}, true};
    }

    // Execute tool calls
    auto tool_results = execute_tool_calls(pending_tool_calls);
    for (auto& msg : tool_results) {
        history_.push_back(std::move(msg));
    }

    ++iteration_count_;

    // In a real implementation, send updated history to AI provider
    // For now, return a final result
    AgentStepResult result;
    result.assistant_message = "Executed " + std::to_string(pending_tool_calls.size()) + " tool call(s).";
    result.is_final = true;

    history_.push_back({"assistant", result.assistant_message, "", ""});

    return result;
}

std::string AgentLoop::format_request(const std::vector<AgentMessage>& messages) const {
    // Format messages according to the provider protocol
    std::string result = "{\"model\":\"" + config_.model + "\",\"messages\":[";

    for (std::size_t i = 0; i < messages.size(); ++i) {
        if (i > 0) result += ",";
        result += "{\"role\":\"" + messages[i].role + "\",\"content\":\"" + messages[i].content + "\"}";
    }

    result += "]";

    // Add provider-specific fields
    switch (config_.provider) {
        case AIProvider::LiteLLM:
            // LiteLLM uses OpenAI-compatible format
            result += ",\"temperature\":" + std::to_string(config_.temperature);
            break;
        case AIProvider::Claude:
            // Claude uses Anthropic format with max_tokens
            result += ",\"max_tokens\":4096";
            break;
        case AIProvider::ChatGPT:
            // ChatGPT uses OpenAI format
            result += ",\"temperature\":" + std::to_string(config_.temperature);
            break;
    }

    result += "}";
    return result;
}

AgentStepResult AgentLoop::parse_response(const std::string& response) const {
    // Stub: parse a response string into an AgentStepResult
    AgentStepResult result;
    result.assistant_message = response;
    result.is_final = true;
    return result;
}

void AgentLoop::clear_history() {
    history_.clear();
    iteration_count_ = 0;

    // Re-add system prompt
    if (initialized_) {
        history_.push_back({"system", config_.system_prompt, "", ""});
    }
}

std::vector<JsonValue> AgentLoop::get_tool_definitions() const {
    std::vector<JsonValue> tools;
    if (!router_) return tools;

    for (const auto& name : router_->all_tools()) {
        auto tool = router_->get_tool(name);
        if (tool) {
            JsonValue::Object tool_def;
            tool_def["name"] = JsonValue(tool->name);
            tool_def["description"] = JsonValue(tool->description);
            tool_def["category"] = JsonValue(tool->category);

            // Format depends on provider
            JsonValue::Object wrapper;
            switch (config_.provider) {
                case AIProvider::LiteLLM:
                case AIProvider::ChatGPT:
                    wrapper["type"] = JsonValue("function");
                    wrapper["function"] = JsonValue(tool_def);
                    break;
                case AIProvider::Claude:
                    wrapper = tool_def;
                    wrapper["input_schema"] = JsonValue(JsonValue::Object{
                        {"type", JsonValue("object")},
                        {"properties", JsonValue(JsonValue::Object{})}
                    });
                    break;
            }
            tools.push_back(JsonValue(wrapper));
        }
    }

    return tools;
}

std::vector<AgentMessage> AgentLoop::execute_tool_calls(const std::vector<AgentToolCall>& calls) {
    std::vector<AgentMessage> results;

    for (const auto& call : calls) {
        // Build a JSON-RPC request for each tool call
        JsonRpcRequest req;
        req.method = call.name;
        req.params = call.arguments;
        req.id = JsonValue(call.id);

        auto response = router_->process(req);

        AgentMessage msg;
        msg.role = "tool";
        msg.tool_call_id = call.id;
        msg.tool_name = call.name;
        msg.content = response.result.to_json();

        results.push_back(std::move(msg));

        Log::write(LogLevel::Debug, "AgentLoop",
            "Executed tool: " + call.name + " -> " + response.result.to_json());
    }

    return results;
}

} // namespace kepler::mcp
