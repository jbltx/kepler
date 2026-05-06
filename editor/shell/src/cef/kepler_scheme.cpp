#include "kepler/editor/kepler_scheme.hpp"
#include "kepler/core/log.hpp"

#if defined(KEPLER_HAS_CEF)
#  include "include/cef_scheme.h"
#  include "include/wrapper/cef_stream_resource_handler.h"
#  include "include/wrapper/cef_helpers.h"
#  include <unordered_map>
#endif

namespace kepler::editor {

namespace {
std::string g_app_root;
}

#if defined(KEPLER_HAS_CEF)

namespace {

std::string mime_for_extension(const std::string& path) {
    static const std::unordered_map<std::string, std::string> table = {
        {".html", "text/html"},  {".htm",  "text/html"},
        {".js",   "text/javascript"}, {".mjs", "text/javascript"},
        {".css",  "text/css"},   {".json", "application/json"},
        {".svg",  "image/svg+xml"}, {".png", "image/png"},
        {".jpg",  "image/jpeg"}, {".jpeg", "image/jpeg"},
        {".gif",  "image/gif"},  {".woff", "font/woff"},
        {".woff2","font/woff2"}, {".map",  "application/json"},
    };
    auto dot = path.find_last_of('.');
    if (dot == std::string::npos) return "application/octet-stream";
    auto it = table.find(path.substr(dot));
    return it == table.end() ? "application/octet-stream" : it->second;
}

class KeplerSchemeHandlerFactory : public CefSchemeHandlerFactory {
public:
    CefRefPtr<CefResourceHandler> Create(CefRefPtr<CefBrowser>,
                                         CefRefPtr<CefFrame>,
                                         const CefString& /*scheme_name*/,
                                         CefRefPtr<CefRequest> request) override {
        CEF_REQUIRE_IO_THREAD();
        std::string url = request->GetURL().ToString();
        const std::string prefix = "kepler://app/";
        if (url.compare(0, prefix.size(), prefix) != 0) return nullptr;
        std::string rel = url.substr(prefix.size());
        if (rel.empty()) rel = "index.html";
        if (auto q = rel.find_first_of("?#"); q != std::string::npos) rel.resize(q);

        const std::string full = g_app_root + "/" + rel;

        // CreateForFile gives a stream that owns the file handle and reads
        // lazily as the browser requests bytes. Avoids the use-after-free
        // we'd hit with CreateForData(buffer.data(), ...) when buffer is a
        // local std::string.
        CefRefPtr<CefStreamReader> stream = CefStreamReader::CreateForFile(full);
        if (!stream) {
            Log::write(LogLevel::Warn, "kepler-scheme", "404: " + full);
            return nullptr;
        }
        return new CefStreamResourceHandler(mime_for_extension(rel), stream);
    }

    IMPLEMENT_REFCOUNTING(KeplerSchemeHandlerFactory);
};

} // namespace

void register_kepler_scheme(const std::string& app_root) {
    g_app_root = app_root;
    CefRegisterSchemeHandlerFactory("kepler", "app", new KeplerSchemeHandlerFactory());
    Log::write(LogLevel::Info, "kepler-scheme",
               "registered kepler://app/ → " + app_root);
}

void unregister_kepler_scheme() {
    CefClearSchemeHandlerFactories();
    g_app_root.clear();
}

#else  // !KEPLER_HAS_CEF

void register_kepler_scheme(const std::string& app_root) {
    g_app_root = app_root;
    Log::write(LogLevel::Info, "kepler-scheme",
               "no-op (built without KEPLER_HAS_CEF); root=" + app_root);
}

void unregister_kepler_scheme() {
    g_app_root.clear();
}

#endif

std::string kepler_app_url(const std::string& path) {
    return "kepler://app/" + path;
}

} // namespace kepler::editor
