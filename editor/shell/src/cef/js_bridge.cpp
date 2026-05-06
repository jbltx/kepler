#include "kepler/editor/js_bridge.hpp"

#if defined(KEPLER_HAS_CEF)

#include "kepler/editor/mcp_host.hpp"
#include "kepler/core/log.hpp"

namespace kepler::editor {

bool KeplerQueryHandler::OnQuery(CefRefPtr<CefBrowser>,
                                  CefRefPtr<CefFrame>,
                                  int64_t /*query_id*/,
                                  const CefString& request,
                                  bool /*persistent*/,
                                  CefRefPtr<Callback> callback) {
    // The renderer side packages each call as the raw JSON-RPC message body
    // so the bridge can pass it through to the MCP server unchanged.
    std::string response = host_.process(request.ToString());
    callback->Success(response);
    return true;
}

} // namespace kepler::editor

#endif // KEPLER_HAS_CEF
