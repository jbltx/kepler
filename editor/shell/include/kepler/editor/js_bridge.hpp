#pragma once

// Phase 4: JS↔C++ bridge that exposes window.kepler.call(method, params) to
// the React app loaded in the CEF browser. Uses CEF's CefMessageRouter to
// avoid per-call CefProcessMessage boilerplate.
//
// All bridge code is gated on KEPLER_HAS_CEF; when CEF is not enabled, the
// shell still builds but the bridge is inert.

#if defined(KEPLER_HAS_CEF)

#include "include/wrapper/cef_message_router.h"

#include <functional>

namespace kepler::editor {

class MCPHost;

/// Sink invoked when JS calls `viewport.set_bounds`. Coordinates are [0..1]
/// fractions of the OS window. Editor-shell only — engine MCPHost is unaware.
using ViewportBoundsSink = std::function<void(float x, float y, float w, float h)>;

/// Browser-side message-router handler that forwards JS queries to the shared
/// MCPHost. Editor-only methods like `viewport.set_bounds` are intercepted
/// before MCPHost so they don't pollute the engine RPC surface.
class KeplerQueryHandler : public CefMessageRouterBrowserSide::Handler {
public:
    KeplerQueryHandler(MCPHost& host, ViewportBoundsSink viewport_sink)
        : host_(host), viewport_sink_(std::move(viewport_sink)) {}

    bool OnQuery(CefRefPtr<CefBrowser> browser,
                 CefRefPtr<CefFrame> frame,
                 int64_t query_id,
                 const CefString& request,
                 bool persistent,
                 CefRefPtr<Callback> callback) override;

private:
    MCPHost& host_;
    ViewportBoundsSink viewport_sink_;
};

} // namespace kepler::editor

#endif // KEPLER_HAS_CEF
