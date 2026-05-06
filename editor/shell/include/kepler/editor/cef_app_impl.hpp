#pragma once

// Phase 2 placeholder for our CefApp / CefBrowserProcessHandler implementation.
//
// When KEPLER_HAS_CEF is defined, this header pulls in CEF and declares the
// browser-process-side handlers. Phase 4 extends this with the JS bridge
// (render-process-side context handler).

#if defined(KEPLER_HAS_CEF)

#include "include/cef_app.h"

namespace kepler::editor {

class CefAppImpl
    : public CefApp,
      public CefBrowserProcessHandler {
public:
    CefAppImpl() = default;

    // CefApp:
    CefRefPtr<CefBrowserProcessHandler> GetBrowserProcessHandler() override { return this; }

    // CefBrowserProcessHandler:
    void OnContextInitialized() override;

private:
    IMPLEMENT_REFCOUNTING(CefAppImpl);
};

} // namespace kepler::editor

#endif // KEPLER_HAS_CEF
