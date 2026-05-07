#pragma once

// Browser-process CefApp implementation. Owns the message-router that bridges
// window.kepler.call → MCPHost::process. Constructed by CefLifecycle on init.

#if defined(KEPLER_HAS_CEF)

#include "include/cef_app.h"
#include "include/cef_scheme.h"
#include "include/wrapper/cef_message_router.h"

#include "kepler/editor/cef_client_impl.hpp"
#include "kepler/editor/cef_lifecycle.hpp"  // CefChildBounds

#include <string>

namespace kepler::editor {

class MCPHost;
class KeplerQueryHandler;

class CefAppImpl
    : public CefApp,
      public CefBrowserProcessHandler {
public:
    CefAppImpl(MCPHost* host,
               std::string initial_url,
               std::string web_root,
               void* parent_view,
               CefChildBounds child_bounds,
               ViewportBoundsCallback viewport_bounds_cb = {});

    // CefApp:
    CefRefPtr<CefBrowserProcessHandler> GetBrowserProcessHandler() override { return this; }
    void OnRegisterCustomSchemes(CefRawPtr<CefSchemeRegistrar> registrar) override;
    void OnBeforeCommandLineProcessing(const CefString& process_type,
                                       CefRefPtr<CefCommandLine> command_line) override;

    // CefBrowserProcessHandler:
    void OnContextInitialized() override;

    /// Browser-side message router shared with CefClientImpl so the per-browser
    /// callbacks can forward to it.
    CefRefPtr<CefMessageRouterBrowserSide> message_router() { return message_router_; }

private:
    MCPHost* host_;
    std::string initial_url_;
    std::string web_root_;
    void* parent_view_ = nullptr;
    CefChildBounds child_bounds_{};
    ViewportBoundsCallback viewport_bounds_cb_;
    CefRefPtr<CefMessageRouterBrowserSide> message_router_;
    CefRefPtr<CefClientImpl> client_;

    IMPLEMENT_REFCOUNTING(CefAppImpl);
};

/// Inline so HelperApp (which doesn't link kepler::editor_shell) can call it.
/// Custom-scheme registration must be symmetric across browser/renderer.
inline void register_kepler_custom_scheme(CefRawPtr<CefSchemeRegistrar> registrar) {
    registrar->AddCustomScheme("kepler",
        CEF_SCHEME_OPTION_STANDARD |
        CEF_SCHEME_OPTION_SECURE |
        CEF_SCHEME_OPTION_CORS_ENABLED |
        CEF_SCHEME_OPTION_FETCH_ENABLED);
}

} // namespace kepler::editor

#endif // KEPLER_HAS_CEF
