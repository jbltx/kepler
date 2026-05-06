#include "kepler/editor/cef_app_impl.hpp"

#if defined(KEPLER_HAS_CEF)

#include "kepler/core/log.hpp"
#include "kepler/editor/cef_client_impl.hpp"

#include "include/cef_browser.h"
#include "include/wrapper/cef_helpers.h"

namespace kepler::editor {

void CefAppImpl::OnContextInitialized() {
    CEF_REQUIRE_UI_THREAD();

    CefWindowInfo window_info;
    CefBrowserSettings browser_settings;

    // Phase 2 spike: open a top-level browser pointing at the in-binary
    // hello.html resource. Phase 3 swaps this for the React app.
#  if defined(__APPLE__) || defined(_WIN32) || defined(__linux__)
    window_info.SetAsPopup(nullptr, "Kepler — Hello CEF");
#  endif

    CefBrowserHost::CreateBrowser(
        window_info,
        new CefClientImpl(),
        "data:text/html,<h1>Hello%20Kepler</h1>",
        browser_settings,
        nullptr, nullptr);

    Log::write(LogLevel::Info, "CefAppImpl", "OnContextInitialized — created Hello browser");
}

} // namespace kepler::editor

#endif // KEPLER_HAS_CEF
