#pragma once

#if defined(KEPLER_HAS_CEF)

#include "include/cef_client.h"
#include "include/cef_life_span_handler.h"
#include "include/cef_load_handler.h"

namespace kepler::editor {

/// CefClient implementation for the editor's CEF browsers.
///
/// Phase 2: load + lifespan tracking, no JS bridge yet (that arrives in Phase 4).
class CefClientImpl
    : public CefClient,
      public CefLifeSpanHandler,
      public CefLoadHandler {
public:
    CefClientImpl() = default;

    // CefClient:
    CefRefPtr<CefLifeSpanHandler> GetLifeSpanHandler() override { return this; }
    CefRefPtr<CefLoadHandler>     GetLoadHandler()     override { return this; }

    // CefLifeSpanHandler:
    void OnAfterCreated(CefRefPtr<CefBrowser> browser) override;
    bool DoClose(CefRefPtr<CefBrowser> browser) override;
    void OnBeforeClose(CefRefPtr<CefBrowser> browser) override;

    // CefLoadHandler:
    void OnLoadEnd(CefRefPtr<CefBrowser> browser,
                   CefRefPtr<CefFrame> frame,
                   int httpStatusCode) override;

    [[nodiscard]] int browser_count() const { return browser_count_; }

private:
    int browser_count_ = 0;

    IMPLEMENT_REFCOUNTING(CefClientImpl);
};

} // namespace kepler::editor

#endif // KEPLER_HAS_CEF
