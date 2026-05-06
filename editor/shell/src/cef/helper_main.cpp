// CEF helper-process entry point.
//
// On macOS, CEF requires separate executables (one per Helper variant) bundled
// inside the main app's Frameworks/. Each helper is a tiny binary whose only
// job is to call CefExecuteProcess(). The renderer-process variant also
// installs the JS-bridge handler so window.kepler.call works.

#if defined(KEPLER_HAS_CEF)

#include "include/cef_app.h"

#  if defined(__APPLE__)
#    include "include/wrapper/cef_library_loader.h"
#  endif

#  include "kepler/editor/cef_app_impl.hpp"          // for register_kepler_custom_scheme
#  include "kepler/editor/render_process_handler.hpp"

namespace {
class HelperApp : public CefApp {
public:
    HelperApp() : render_handler_(new kepler::editor::KeplerRenderProcessHandler()) {}

    CefRefPtr<CefRenderProcessHandler> GetRenderProcessHandler() override {
        return render_handler_;
    }

    // Custom-scheme registration must match the browser-process app exactly,
    // otherwise the renderer treats kepler:// as an opaque/non-secure origin.
    void OnRegisterCustomSchemes(CefRawPtr<CefSchemeRegistrar> registrar) override {
        kepler::editor::register_kepler_custom_scheme(registrar);
    }

private:
    CefRefPtr<kepler::editor::KeplerRenderProcessHandler> render_handler_;
    IMPLEMENT_REFCOUNTING(HelperApp);
};
} // namespace

int main(int argc, char* argv[]) {
#  if defined(__APPLE__)
    CefScopedLibraryLoader loader;
    if (!loader.LoadInHelper()) {
        return 1;
    }
#  endif

    CefMainArgs main_args(argc, argv);
    return CefExecuteProcess(main_args, new HelperApp(), nullptr);
}

#else  // KEPLER_HAS_CEF

int main(int, char*[]) { return 0; }

#endif
