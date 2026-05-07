#include "kepler/editor/js_bridge.hpp"

#if defined(KEPLER_HAS_CEF)

#include "kepler/editor/mcp_host.hpp"
#include "kepler/core/log.hpp"
#include "kepler/mcp/json_rpc.hpp"

namespace kepler::editor {

namespace {

// Editor-only methods are intercepted ahead of MCPHost. Returning a value
// signals "handled here"; nullopt means fall through to the engine.
std::optional<std::string> handle_editor_method(
    const mcp::JsonRpcRequest& req,
    const ViewportBoundsSink& sink) {
    if (req.method != "viewport.set_bounds") return std::nullopt;
    auto pull = [&](const char* k, float fallback) {
        auto v = req.params[k];
        if (v.is_float()) return static_cast<float>(v.as_float());
        if (v.is_int())   return static_cast<float>(v.as_int());
        return fallback;
    };
    if (sink) sink(pull("x", 0.f), pull("y", 0.f), pull("w", 1.f), pull("h", 1.f));
    return mcp::JsonRpcResponse::success(req.id, mcp::JsonValue::Object{}).to_json();
}

} // namespace

bool KeplerQueryHandler::OnQuery(CefRefPtr<CefBrowser>,
                                  CefRefPtr<CefFrame>,
                                  int64_t /*query_id*/,
                                  const CefString& request,
                                  bool /*persistent*/,
                                  CefRefPtr<Callback> callback) {
    std::string body = request.ToString();

    if (auto req = mcp::JsonRpcRequest::from_json(body)) {
        if (auto editor_reply = handle_editor_method(*req, viewport_sink_)) {
            callback->Success(*editor_reply);
            return true;
        }
    }

    Log::write(LogLevel::Info, "js_bridge",
               "OnQuery (" + std::to_string(body.size()) + " bytes): " +
               body.substr(0, 120));
    std::string response = host_.process(body);
    Log::write(LogLevel::Info, "js_bridge",
               "  → " + response.substr(0, 200));
    callback->Success(response);
    return true;
}

} // namespace kepler::editor

#endif // KEPLER_HAS_CEF
