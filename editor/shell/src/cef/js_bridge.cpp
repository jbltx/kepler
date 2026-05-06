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
    std::string body = request.ToString();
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
