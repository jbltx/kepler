#include "kepler/daemon/message_dispatcher.hpp"
#include "kepler/core/log.hpp"
#include "kepler/mcp/json_rpc.hpp"

#include <cstdint>

namespace kepler::daemon {

MessageDispatcher::MessageDispatcher(SessionManager& session_manager)
    : session_manager_(session_manager) {}

std::string MessageDispatcher::dispatch(const std::string& message) {
    // Parse the JSON-RPC request.
    auto request = mcp::JsonRpcRequest::from_json(message);
    if (!request.has_value()) {
        return make_error("null", -32700, "Parse error");
    }

    const auto& method = request->method;
    std::string id_json = request->id.to_json();

    // Session lifecycle methods.
    if (method == "session.open") {
        auto project_path = request->params["project_path"];
        if (!project_path.is_string()) {
            return make_error(id_json, -32602, "Missing required param: project_path");
        }
        return handle_session_open(id_json, project_path.as_string());
    }

    if (method == "session.close") {
        auto session_id = request->params["session_id"];
        if (!session_id.is_string()) {
            return make_error(id_json, -32602, "Missing required param: session_id");
        }
        return handle_session_close(id_json, session_id.as_string());
    }

    if (method == "session.list") {
        return handle_session_list(id_json);
    }

    // Viewport methods.
    if (method == "viewport.attach") {
        auto session_id = request->params["session_id"];
        auto parent_handle_val = request->params["parent_handle"];
        auto bounds_val = request->params["bounds"];

        if (!session_id.is_string()) {
            return make_error(id_json, -32602, "Missing required param: session_id");
        }

        // parent_handle is transmitted as a numeric value (pointer address).
        void* parent_handle = nullptr;
        if (parent_handle_val.is_int()) {
            parent_handle = reinterpret_cast<void*>(static_cast<uintptr_t>(parent_handle_val.as_int()));
        }

        ViewportBounds bounds{};
        if (bounds_val.is_object()) {
            auto x = bounds_val["x"];
            auto y = bounds_val["y"];
            auto w = bounds_val["width"];
            auto h = bounds_val["height"];
            if (x.is_int()) bounds.x = static_cast<i32>(x.as_int());
            if (y.is_int()) bounds.y = static_cast<i32>(y.as_int());
            if (w.is_int()) bounds.width = static_cast<u32>(w.as_int());
            if (h.is_int()) bounds.height = static_cast<u32>(h.as_int());
        }

        return handle_viewport_attach(id_json, session_id.as_string(), parent_handle, bounds);
    }

    if (method == "viewport.resize") {
        auto session_id = request->params["session_id"];
        auto bounds_val = request->params["bounds"];

        if (!session_id.is_string()) {
            return make_error(id_json, -32602, "Missing required param: session_id");
        }

        ViewportBounds bounds{};
        if (bounds_val.is_object()) {
            auto x = bounds_val["x"];
            auto y = bounds_val["y"];
            auto w = bounds_val["width"];
            auto h = bounds_val["height"];
            if (x.is_int()) bounds.x = static_cast<i32>(x.as_int());
            if (y.is_int()) bounds.y = static_cast<i32>(y.as_int());
            if (w.is_int()) bounds.width = static_cast<u32>(w.as_int());
            if (h.is_int()) bounds.height = static_cast<u32>(h.as_int());
        }

        return handle_viewport_resize(id_json, session_id.as_string(), bounds);
    }

    if (method == "viewport.detach") {
        auto session_id = request->params["session_id"];
        if (!session_id.is_string()) {
            return make_error(id_json, -32602, "Missing required param: session_id");
        }
        return handle_viewport_detach(id_json, session_id.as_string());
    }

    // All other methods: forward to session's MCP server.
    auto session_id_val = request->params["session_id"];
    if (!session_id_val.is_string()) {
        return make_error(id_json, -32602, "Missing required param: session_id");
    }

    auto* session = session_manager_.find_session(session_id_val.as_string());
    if (!session) {
        return make_error(id_json, -32602, "Session not found: " + session_id_val.as_string());
    }

    // Forward the original message to the session's MCP server.
    return session->process_message(message);
}

std::string MessageDispatcher::handle_session_open(const std::string& id_json,
                                                    const std::string& project_path) {
    std::string session_id = session_manager_.create_session(project_path);
    if (session_id.empty()) {
        return make_error(id_json, -32603, "Failed to create session");
    }

    return make_success(id_json,
        R"({"session_id":")" + session_id + R"(","project_path":")" + project_path + R"("})");
}

std::string MessageDispatcher::handle_session_close(const std::string& id_json,
                                                     const std::string& session_id) {
    if (!session_manager_.destroy_session(session_id)) {
        return make_error(id_json, -32602, "Session not found: " + session_id);
    }
    return make_success(id_json, R"({"status":"closed"})");
}

std::string MessageDispatcher::handle_session_list(const std::string& id_json) {
    auto ids = session_manager_.all_session_ids();
    std::string sessions_json = "[";
    for (std::size_t i = 0; i < ids.size(); ++i) {
        auto* session = session_manager_.find_session(ids[i]);
        if (i > 0) sessions_json += ",";
        sessions_json += R"({"id":")" + ids[i] + R"(","project_path":")" +
                         (session ? session->project_path() : "") + R"("})";
    }
    sessions_json += "]";

    return make_success(id_json, R"({"sessions":)" + sessions_json + "}");
}

std::string MessageDispatcher::handle_viewport_attach(const std::string& id_json,
                                                       const std::string& session_id,
                                                       void* parent_handle,
                                                       const ViewportBounds& bounds) {
    auto* session = session_manager_.find_session(session_id);
    if (!session) {
        return make_error(id_json, -32602, "Session not found: " + session_id);
    }

    if (!session->attach_viewport(parent_handle, bounds)) {
        return make_error(id_json, -32603, "Failed to attach viewport");
    }

    return make_success(id_json, R"({"status":"attached"})");
}

std::string MessageDispatcher::handle_viewport_resize(const std::string& id_json,
                                                       const std::string& session_id,
                                                       const ViewportBounds& bounds) {
    auto* session = session_manager_.find_session(session_id);
    if (!session) {
        return make_error(id_json, -32602, "Session not found: " + session_id);
    }

    session->resize_viewport(bounds);
    return make_success(id_json, R"({"status":"resized"})");
}

std::string MessageDispatcher::handle_viewport_detach(const std::string& id_json,
                                                       const std::string& session_id) {
    auto* session = session_manager_.find_session(session_id);
    if (!session) {
        return make_error(id_json, -32602, "Session not found: " + session_id);
    }

    session->detach_viewport();
    return make_success(id_json, R"({"status":"detached"})");
}

std::string MessageDispatcher::make_success(const std::string& id_json,
                                             const std::string& result_json) {
    return R"({"jsonrpc":"2.0","result":)" + result_json + R"(,"id":)" + id_json + "}";
}

std::string MessageDispatcher::make_error(const std::string& id_json,
                                           int code, const std::string& message) {
    return R"({"jsonrpc":"2.0","error":{"code":)" + std::to_string(code) +
           R"(,"message":")" + message + R"("},"id":)" + id_json + "}";
}

} // namespace kepler::daemon
