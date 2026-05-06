#include "kepler/editor/cef_client_impl.hpp"

#if defined(KEPLER_HAS_CEF)

#include "kepler/core/log.hpp"

#include "include/cef_browser.h"
#include "include/wrapper/cef_helpers.h"

namespace kepler::editor {

void CefClientImpl::OnAfterCreated(CefRefPtr<CefBrowser> browser) {
    CEF_REQUIRE_UI_THREAD();
    ++browser_count_;
    Log::write(LogLevel::Info, "CefClientImpl",
               "browser created (count=" + std::to_string(browser_count_) + ")");
}

bool CefClientImpl::DoClose(CefRefPtr<CefBrowser>) {
    CEF_REQUIRE_UI_THREAD();
    return false;  // allow default close
}

void CefClientImpl::OnBeforeClose(CefRefPtr<CefBrowser>) {
    CEF_REQUIRE_UI_THREAD();
    if (--browser_count_ == 0) {
        Log::write(LogLevel::Info, "CefClientImpl", "last browser closed");
    }
}

void CefClientImpl::OnLoadEnd(CefRefPtr<CefBrowser>,
                               CefRefPtr<CefFrame> frame,
                               int httpStatusCode) {
    CEF_REQUIRE_UI_THREAD();
    if (frame->IsMain()) {
        Log::write(LogLevel::Info, "CefClientImpl",
                   "main frame load complete (status=" +
                   std::to_string(httpStatusCode) + ")");
    }
}

} // namespace kepler::editor

#endif // KEPLER_HAS_CEF
