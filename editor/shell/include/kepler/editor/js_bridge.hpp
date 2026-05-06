#pragma once

// Phase 4: JS↔C++ bridge that exposes window.kepler.call(method, params) to
// the React app loaded in the CEF browser. Uses CEF's CefMessageRouter to
// avoid per-call CefProcessMessage boilerplate.
//
// All bridge code is gated on KEPLER_HAS_CEF; when CEF is not enabled, the
// shell still builds but the bridge is inert.

#if defined(KEPLER_HAS_CEF)

#include "include/wrapper/cef_message_router.h"

namespace kepler::editor {

class MCPHost;

/// Browser-side message-router handler that forwards every JS query to the
/// shared MCPHost and replies with the JSON-RPC response.
class KeplerQueryHandler : public CefMessageRouterBrowserSide::Handler {
public:
    explicit KeplerQueryHandler(MCPHost& host) : host_(host) {}

    bool OnQuery(CefRefPtr<CefBrowser> browser,
                 CefRefPtr<CefFrame> frame,
                 int64_t query_id,
                 const CefString& request,
                 bool persistent,
                 CefRefPtr<Callback> callback) override;

private:
    MCPHost& host_;
};

} // namespace kepler::editor

#endif // KEPLER_HAS_CEF
