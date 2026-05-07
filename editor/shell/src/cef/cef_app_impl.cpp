#include "kepler/editor/cef_app_impl.hpp"

#if defined(KEPLER_HAS_CEF)

#include "kepler/core/log.hpp"
#include "kepler/editor/cef_client_impl.hpp"
#include "kepler/editor/js_bridge.hpp"
#include "kepler/editor/kepler_scheme.hpp"
#include "kepler/editor/mcp_host.hpp"
#include "kepler/editor/render_handler.hpp"

#include "include/cef_browser.h"
#include "include/cef_scheme.h"
#include "include/wrapper/cef_helpers.h"

namespace kepler::editor {

CefAppImpl::CefAppImpl(MCPHost* host,
                       std::string initial_url,
                       std::string web_root,
                       CefRefPtr<KeplerRenderHandler> render_handler,
                       ViewportBoundsCallback viewport_bounds_cb,
                       bool open_devtools)
    : host_(host),
      initial_url_(std::move(initial_url)),
      web_root_(std::move(web_root)),
      render_handler_(std::move(render_handler)),
      viewport_bounds_cb_(std::move(viewport_bounds_cb)),
      open_devtools_(open_devtools) {}

void CefAppImpl::OnRegisterCustomSchemes(CefRawPtr<CefSchemeRegistrar> registrar) {
    register_kepler_custom_scheme(registrar);
}

void CefAppImpl::OnBeforeCommandLineProcessing(const CefString& /*process_type*/,
                                                CefRefPtr<CefCommandLine> command_line) {
    // Skip the macOS Keychain prompt that fires every launch because the
    // unsigned/changing dev build doesn't match the previous app's ACL on
    // the Chromium OSCrypt encryption key. Mock keychain stores the key
    // in memory only — fine for dev. Production should code-sign and remove.
    if (!command_line->HasSwitch("use-mock-keychain")) {
        command_line->AppendSwitch("use-mock-keychain");
    }
    // Also disable the password manager UI surface entirely — the editor has
    // no use for it and it's another source of OS keychain prompts.
    if (!command_line->HasSwitch("disable-features")) {
        command_line->AppendSwitchWithValue("disable-features",
                                            "PasswordManagerOnboarding");
    }
}

void CefAppImpl::OnContextInitialized() {
    CEF_REQUIRE_UI_THREAD();

    // kepler://app/ → on-disk web_root. Must be registered after CefInitialize
    // and before CreateBrowser navigates to it.
    if (!web_root_.empty()) {
        register_kepler_scheme(web_root_);
    }

    CefMessageRouterConfig config;
    config.js_query_function  = "_kepler_query";
    config.js_cancel_function = "_kepler_cancel";
    message_router_ = CefMessageRouterBrowserSide::Create(config);
    if (host_) {
        message_router_->AddHandler(
            new KeplerQueryHandler(*host_, viewport_bounds_cb_), /*first=*/true);
    } else {
        Log::write(LogLevel::Warn, "CefAppImpl",
                   "No MCPHost provided; window.kepler.call will be a no-op");
    }

    client_ = new CefClientImpl(message_router_, render_handler_, open_devtools_);

    CefWindowInfo window_info;
    CefBrowserSettings browser_settings;
    // Per-browser background also transparent (matches CefSettings default).
    browser_settings.background_color = CefColorSetARGB(0, 0, 0, 0);
    browser_settings.windowless_frame_rate = 60;

    // Windowless: CEF renders into KeplerRenderHandler::OnPaint instead of
    // creating its own NSView. We composite the result into Vulkan.
    window_info.SetAsWindowless(kNullWindowHandle);

    CefBrowserHost::CreateBrowser(window_info, client_, initial_url_,
                                  browser_settings, nullptr, nullptr);

    Log::write(LogLevel::Info, "CefAppImpl",
               "OnContextInitialized — windowless browser at " + initial_url_);
}

} // namespace kepler::editor

#endif // KEPLER_HAS_CEF
