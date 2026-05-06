#pragma once

// Phase 4: render-process-side context handler that injects window.kepler.call
// into every frame's V8 context. The implementation lives in the helper exe.

#if defined(KEPLER_HAS_CEF)

#include "include/cef_app.h"
#include "include/wrapper/cef_message_router.h"

namespace kepler::editor {

class KeplerRenderProcessHandler : public CefRenderProcessHandler {
public:
    KeplerRenderProcessHandler();

    void OnWebKitInitialized() override;
    void OnContextCreated(CefRefPtr<CefBrowser> browser,
                          CefRefPtr<CefFrame> frame,
                          CefRefPtr<CefV8Context> context) override;
    void OnContextReleased(CefRefPtr<CefBrowser> browser,
                           CefRefPtr<CefFrame> frame,
                           CefRefPtr<CefV8Context> context) override;
    bool OnProcessMessageReceived(CefRefPtr<CefBrowser> browser,
                                  CefRefPtr<CefFrame> frame,
                                  CefProcessId source_process,
                                  CefRefPtr<CefProcessMessage> message) override;

private:
    CefRefPtr<CefMessageRouterRendererSide> message_router_;

    IMPLEMENT_REFCOUNTING(KeplerRenderProcessHandler);
};

} // namespace kepler::editor

#endif // KEPLER_HAS_CEF
