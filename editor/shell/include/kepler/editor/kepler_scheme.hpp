#pragma once

// Phase 3: custom CEF scheme `kepler://app/...` that serves files from disk.
//
// In Phase 3 we point the scheme handler at editor/web/dist/. The handler
// resolves URL paths relative to a configured root directory and infers
// MIME types from the file extension.
//
// Like the rest of the cef_* infrastructure, this collapses to a no-op when
// the build wasn't compiled with KEPLER_HAS_CEF.

#include <string>

namespace kepler::editor {

/// Register the kepler:// scheme factory globally. Must be called once before
/// CefInitialize. `app_root` is the directory served at kepler://app/.
void register_kepler_scheme(const std::string& app_root);

/// Reset registration. Call after CefShutdown.
void unregister_kepler_scheme();

/// Returns the URL the host should navigate browsers to.
std::string kepler_app_url(const std::string& path = "index.html");

} // namespace kepler::editor
