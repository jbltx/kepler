#include "kepler/editor/cef_app_impl.hpp"

#if defined(KEPLER_HAS_CEF)

#include "kepler/core/log.hpp"
#include "kepler/editor/cef_client_impl.hpp"
#include "kepler/editor/js_bridge.hpp"
#include "kepler/editor/mcp_host.hpp"

#include "include/cef_browser.h"
#include "include/wrapper/cef_helpers.h"

namespace kepler::editor {

CefAppImpl::CefAppImpl(MCPHost* host, std::string initial_url)
    : host_(host), initial_url_(std::move(initial_url)) {}

void CefAppImpl::OnContextInitialized() {
    CEF_REQUIRE_UI_THREAD();

    // Browser-side router that pairs with the renderer-side router installed
    // by KeplerRenderProcessHandler.
    CefMessageRouterConfig config;
    config.js_query_function  = "_kepler_query";
    config.js_cancel_function = "_kepler_cancel";
    message_router_ = CefMessageRouterBrowserSide::Create(config);
    if (host_) {
        message_router_->AddHandler(new KeplerQueryHandler(*host_), /*first=*/true);
    } else {
        Log::write(LogLevel::Warn, "CefAppImpl",
                   "No MCPHost provided; window.kepler.call will be a no-op");
    }

    client_ = new CefClientImpl(message_router_);

    CefWindowInfo window_info;
    CefBrowserSettings browser_settings;

#  if defined(_WIN32)
    // Windows requires explicit popup flags for native window creation.
    window_info.SetAsPopup(nullptr, "Kepler Editor");
#  endif
    // macOS/Linux: leaving window_info default lets CEF create a top-level
    // native window via the configured runtime style (Chrome by default).
    window_info.runtime_style = CEF_RUNTIME_STYLE_DEFAULT;

    CefBrowserHost::CreateBrowser(window_info, client_, initial_url_,
                                  browser_settings, nullptr, nullptr);

    Log::write(LogLevel::Info, "CefAppImpl",
               "OnContextInitialized — opened browser at " + initial_url_);
}

} // namespace kepler::editor

#endif // KEPLER_HAS_CEF
