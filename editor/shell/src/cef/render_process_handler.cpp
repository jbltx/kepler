#include "kepler/editor/render_process_handler.hpp"

#if defined(KEPLER_HAS_CEF)

#include "kepler/core/log.hpp"

#include "include/cef_browser.h"
#include "include/cef_frame.h"
#include "include/cef_v8.h"

namespace kepler::editor {

KeplerRenderProcessHandler::KeplerRenderProcessHandler() = default;

void KeplerRenderProcessHandler::OnWebKitInitialized() {
    // The message router installs `_kepler_query` and `_kepler_cancel` on
    // every fresh V8 context. We wrap these into a friendlier
    // `window.kepler.call(method, params) → Promise` API in OnContextCreated.
    CefMessageRouterConfig config;
    config.js_query_function   = "_kepler_query";
    config.js_cancel_function  = "_kepler_cancel";
    message_router_ = CefMessageRouterRendererSide::Create(config);
}

void KeplerRenderProcessHandler::OnContextCreated(CefRefPtr<CefBrowser> browser,
                                                   CefRefPtr<CefFrame> frame,
                                                   CefRefPtr<CefV8Context> context) {
    if (message_router_) {
        message_router_->OnContextCreated(browser, frame, context);
    }

    // Inject window.kepler.call into the page context. Runs in the same V8
    // context as the page so window._kepler_query (just installed above) is
    // visible. Plain ExecuteJavaScript is the simplest, leak-free way.
    static constexpr const char* kBridgeJs = R"JS(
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
                                try {
                                    var parsed = JSON.parse(response);
                                    if (parsed.error) reject(new Error(parsed.error.message));
                                    else resolve(parsed.result);
                                } catch (e) { reject(e); }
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
    frame->ExecuteJavaScript(kBridgeJs, frame->GetURL(), 0);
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
