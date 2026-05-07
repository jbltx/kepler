#include "kepler/editor/cef_app_impl.hpp"

#if defined(KEPLER_HAS_CEF)

#include "kepler/core/log.hpp"
#include "kepler/editor/cef_client_impl.hpp"
#include "kepler/editor/js_bridge.hpp"
#include "kepler/editor/kepler_scheme.hpp"
#include "kepler/editor/mcp_host.hpp"

#include "include/cef_browser.h"
#include "include/cef_scheme.h"
#include "include/wrapper/cef_helpers.h"

namespace kepler::editor {

CefAppImpl::CefAppImpl(MCPHost* host,
                       std::string initial_url,
                       std::string web_root,
                       void* parent_view,
                       CefChildBounds child_bounds,
                       ViewportBoundsCallback viewport_bounds_cb)
    : host_(host),
      initial_url_(std::move(initial_url)),
      web_root_(std::move(web_root)),
      parent_view_(parent_view),
      child_bounds_(child_bounds),
      viewport_bounds_cb_(std::move(viewport_bounds_cb)) {}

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

    client_ = new CefClientImpl(message_router_);

    CefWindowInfo window_info;
    CefBrowserSettings browser_settings;

    if (parent_view_) {
        // Embed CEF as a child of the SDL window's NSView (macOS) /
        // HWND (Windows). The native handle was looked up by the host before
        // CEF init.
        CefRect rect(child_bounds_.x, child_bounds_.y,
                     child_bounds_.width, child_bounds_.height);
        window_info.SetAsChild(static_cast<CefWindowHandle>(parent_view_), rect);
        Log::write(LogLevel::Info, "CefAppImpl",
                   "embedding as child view at (" +
                   std::to_string(child_bounds_.x) + "," +
                   std::to_string(child_bounds_.y) + ") " +
                   std::to_string(child_bounds_.width) + "x" +
                   std::to_string(child_bounds_.height));
    } else {
#  if defined(_WIN32)
        window_info.SetAsPopup(nullptr, "Kepler Editor");
#  endif
        window_info.runtime_style = CEF_RUNTIME_STYLE_DEFAULT;
    }

    CefBrowserHost::CreateBrowser(window_info, client_, initial_url_,
                                  browser_settings, nullptr, nullptr);

    Log::write(LogLevel::Info, "CefAppImpl",
               "OnContextInitialized — opened browser at " + initial_url_);
}

} // namespace kepler::editor

#endif // KEPLER_HAS_CEF
