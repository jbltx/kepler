#pragma once

// Browser-process CefApp implementation. Owns the message-router that bridges
// window.kepler.call → MCPHost::process. Constructed by CefLifecycle on init.

#if defined(KEPLER_HAS_CEF)

#include "include/cef_app.h"
#include "include/wrapper/cef_message_router.h"

#include "kepler/editor/cef_client_impl.hpp"

#include <string>

namespace kepler::editor {

class MCPHost;
class KeplerQueryHandler;

class CefAppImpl
    : public CefApp,
      public CefBrowserProcessHandler {
public:
    CefAppImpl(MCPHost* host, std::string initial_url);

    // CefApp:
    CefRefPtr<CefBrowserProcessHandler> GetBrowserProcessHandler() override { return this; }

    // CefBrowserProcessHandler:
    void OnContextInitialized() override;

    /// Browser-side message router shared with CefClientImpl so the per-browser
    /// callbacks can forward to it.
    CefRefPtr<CefMessageRouterBrowserSide> message_router() { return message_router_; }

private:
    MCPHost* host_;
    std::string initial_url_;
    CefRefPtr<CefMessageRouterBrowserSide> message_router_;
    CefRefPtr<CefClientImpl> client_;

    IMPLEMENT_REFCOUNTING(CefAppImpl);
};

} // namespace kepler::editor

#endif // KEPLER_HAS_CEF
