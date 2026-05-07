#pragma once

#if defined(KEPLER_HAS_CEF)

#include "include/cef_client.h"
#include "include/cef_display_handler.h"
#include "include/cef_life_span_handler.h"
#include "include/cef_load_handler.h"
#include "include/cef_render_handler.h"
#include "include/wrapper/cef_message_router.h"

namespace kepler::editor {

/// CefClient implementation for the editor's CEF browsers. Routes
/// CefProcessMessage events into the browser-side message router so the JS
/// bridge resolves window.kepler.call promises. In windowless mode also
/// exposes a CefRenderHandler so we receive OnPaint pixel buffers for the
/// Vulkan compositor.
class CefClientImpl
    : public CefClient,
      public CefDisplayHandler,
      public CefLifeSpanHandler,
      public CefLoadHandler {
public:
    CefClientImpl(CefRefPtr<CefMessageRouterBrowserSide> message_router,
                  CefRefPtr<CefRenderHandler> render_handler = nullptr,
                  bool open_devtools = false);

    // CefClient:
    CefRefPtr<CefDisplayHandler>  GetDisplayHandler()  override { return this; }
    CefRefPtr<CefLifeSpanHandler> GetLifeSpanHandler() override { return this; }
    CefRefPtr<CefLoadHandler>     GetLoadHandler()     override { return this; }
    CefRefPtr<CefRenderHandler>   GetRenderHandler()   override { return render_handler_; }
    bool OnProcessMessageReceived(CefRefPtr<CefBrowser> browser,
                                  CefRefPtr<CefFrame> frame,
                                  CefProcessId source_process,
                                  CefRefPtr<CefProcessMessage> message) override;

    // CefDisplayHandler:
    bool OnConsoleMessage(CefRefPtr<CefBrowser> browser,
                          cef_log_severity_t level,
                          const CefString& message,
                          const CefString& source,
                          int line) override;

    // CefLifeSpanHandler:
    void OnAfterCreated(CefRefPtr<CefBrowser> browser) override;
    bool DoClose(CefRefPtr<CefBrowser> browser) override;
    void OnBeforeClose(CefRefPtr<CefBrowser> browser) override;

    // CefLoadHandler:
    void OnLoadEnd(CefRefPtr<CefBrowser> browser,
                   CefRefPtr<CefFrame> frame,
                   int httpStatusCode) override;

    [[nodiscard]] int browser_count() const { return browser_count_; }
    /// First (= editor) browser, populated in OnAfterCreated. Useful for
    /// SendMouseClickEvent / SendKeyEvent input forwarding from SDL events.
    [[nodiscard]] CefRefPtr<CefBrowser> first_browser() const { return first_browser_; }

private:
    CefRefPtr<CefMessageRouterBrowserSide> message_router_;
    CefRefPtr<CefRenderHandler> render_handler_;
    CefRefPtr<CefBrowser> first_browser_;
    bool open_devtools_ = false;
    bool devtools_shown_ = false;
    int browser_count_ = 0;

    IMPLEMENT_REFCOUNTING(CefClientImpl);
};

} // namespace kepler::editor

#endif // KEPLER_HAS_CEF
