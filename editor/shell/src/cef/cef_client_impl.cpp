#include "kepler/editor/cef_client_impl.hpp"

#if defined(KEPLER_HAS_CEF)

#include "kepler/core/log.hpp"
#include "kepler/editor/native_view.hpp"

#include "include/cef_app.h"
#include "include/cef_browser.h"
#include "include/wrapper/cef_helpers.h"

namespace kepler::editor {

CefClientImpl::CefClientImpl(CefRefPtr<CefMessageRouterBrowserSide> message_router)
    : message_router_(std::move(message_router)) {}

void CefClientImpl::OnAfterCreated(CefRefPtr<CefBrowser> browser) {
    CEF_REQUIRE_UI_THREAD();
    ++browser_count_;
    Log::write(LogLevel::Info, "CefClientImpl",
               "browser created (count=" + std::to_string(browser_count_) + ")");
    // When embedded as a child view, pin it to the right edge of the parent
    // so window resize keeps the CEF panels visible and full-height.
    if (auto host = browser->GetHost()) {
        if (void* nsview = host->GetWindowHandle()) {
            pin_native_view_to_right_edge(nsview);
        }
    }
}

bool CefClientImpl::DoClose(CefRefPtr<CefBrowser>) {
    CEF_REQUIRE_UI_THREAD();
    return false;
}

void CefClientImpl::OnBeforeClose(CefRefPtr<CefBrowser> browser) {
    CEF_REQUIRE_UI_THREAD();
    if (message_router_) {
        message_router_->OnBeforeClose(browser);
    }
    if (--browser_count_ == 0) {
        Log::write(LogLevel::Info, "CefClientImpl", "last browser closed; quitting");
        CefQuitMessageLoop();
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
        // Probe: report the page title and root mount status. React mounting
        // is the only thing that would put children inside #root.
        static constexpr const char* kProbe = R"JS(
            setTimeout(function() {
                var root = document.getElementById('root');
                console.log('PROBE: title=' + JSON.stringify(document.title) +
                            ' root.children=' + (root ? root.children.length : -1) +
                            ' kepler=' + (typeof window.kepler));
            }, 500);
        )JS";
        frame->ExecuteJavaScript(kProbe, frame->GetURL(), 0);
    }
}

bool CefClientImpl::OnConsoleMessage(CefRefPtr<CefBrowser>,
                                      cef_log_severity_t,
                                      const CefString& message,
                                      const CefString& source,
                                      int line) {
    Log::write(LogLevel::Info, "page-console",
               message.ToString() + "  (" + source.ToString() + ":" +
               std::to_string(line) + ")");
    return false;
}

bool CefClientImpl::OnProcessMessageReceived(CefRefPtr<CefBrowser> browser,
                                              CefRefPtr<CefFrame> frame,
                                              CefProcessId source_process,
                                              CefRefPtr<CefProcessMessage> message) {
    if (message_router_) {
        return message_router_->OnProcessMessageReceived(browser, frame,
                                                         source_process, message);
    }
    return false;
}

} // namespace kepler::editor

#endif // KEPLER_HAS_CEF
