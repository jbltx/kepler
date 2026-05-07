#pragma once

// Browser-process CefApp implementation. Owns the message-router that bridges
// window.kepler.call → MCPHost::process. Constructed by CefLifecycle on init.

#if defined(KEPLER_HAS_CEF)

#include "include/cef_app.h"
#include "include/cef_scheme.h"
#include "include/wrapper/cef_message_router.h"

#include "kepler/editor/cef_client_impl.hpp"
#include "kepler/editor/cef_lifecycle.hpp"
#include "kepler/editor/render_handler.hpp"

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
               CefRefPtr<KeplerRenderHandler> render_handler,
               ViewportBoundsCallback viewport_bounds_cb = {},
               bool open_devtools = false);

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

    /// CefClient instance owning the editor browser (lazily created in
    /// OnContextInitialized). Used by EditorApp to walk to the active browser.
    CefRefPtr<CefClientImpl> client() const { return client_; }

private:
    MCPHost* host_;
    std::string initial_url_;
    std::string web_root_;
    CefRefPtr<KeplerRenderHandler> render_handler_;
    ViewportBoundsCallback viewport_bounds_cb_;
    bool open_devtools_ = false;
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
