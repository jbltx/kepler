#include "kepler/editor/render_process_handler.hpp"

#if defined(KEPLER_HAS_CEF)

#include "kepler/core/log.hpp"

#include "include/cef_browser.h"
#include "include/cef_frame.h"
#include "include/cef_v8.h"

namespace kepler::editor {

KeplerRenderProcessHandler::KeplerRenderProcessHandler() = default;

void KeplerRenderProcessHandler::OnWebKitInitialized() {
    // Register window.kepler.call as a CEF JavaScript binding using the
    // message-router renderer-side helper. Each call returns a Promise that
    // resolves with the response payload from the browser-side host.
    CefMessageRouterConfig config;
    config.js_query_function   = "_kepler_query";
    config.js_cancel_function  = "_kepler_cancel";
    message_router_ = CefMessageRouterRendererSide::Create(config);

    const std::string extension_code = R"JS(
        (function() {
            if (window.kepler) return;
            window.kepler = {
                call: function(method, params) {
                    var payload = JSON.stringify({
                        jsonrpc: '2.0',
                        method: method,
                        params: params || {},
                        id: Date.now() + Math.random()
                    });
                    return new Promise(function(resolve, reject) {
                        window._kepler_query({
                            request: payload,
                            persistent: false,
                            onSuccess: function(response) {
                                try { resolve(JSON.parse(response).result); }
                                catch (e) { reject(e); }
                            },
                            onFailure: function(code, msg) {
                                reject(new Error('kepler.call ' + method + ': ' + msg));
                            }
                        });
                    });
                }
            };
        })();
    )JS";
    CefRegisterExtension("v8/kepler", extension_code, nullptr);
}

void KeplerRenderProcessHandler::OnContextCreated(CefRefPtr<CefBrowser> browser,
                                                   CefRefPtr<CefFrame> frame,
                                                   CefRefPtr<CefV8Context> context) {
    if (message_router_) {
        message_router_->OnContextCreated(browser, frame, context);
    }
}

void KeplerRenderProcessHandler::OnContextReleased(CefRefPtr<CefBrowser> browser,
                                                    CefRefPtr<CefFrame> frame,
                                                    CefRefPtr<CefV8Context> context) {
    if (message_router_) {
        message_router_->OnContextReleased(browser, frame, context);
    }
}

bool KeplerRenderProcessHandler::OnProcessMessageReceived(
    CefRefPtr<CefBrowser> browser,
    CefRefPtr<CefFrame> frame,
    CefProcessId source_process,
    CefRefPtr<CefProcessMessage> message) {
    if (message_router_) {
        return message_router_->OnProcessMessageReceived(
            browser, frame, source_process, message);
    }
    return false;
}

} // namespace kepler::editor

#endif // KEPLER_HAS_CEF
