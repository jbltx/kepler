#pragma once

// macOS-only: install a CefAppProtocol-conforming NSApplication subclass
// + an NSApplicationDelegate so [NSApp terminate:] hands control to CEF
// instead of calling exit() directly. Without this, Cmd-Q / window-close /
// SIGINT short-circuits CefShutdown and trips a DCHECK on exit.
//
// Call install_cef_app_shim() AFTER CefInitialize but BEFORE CefRunMessageLoop.

#if defined(__APPLE__)

namespace kepler::editor {

void install_cef_app_shim();

} // namespace kepler::editor

#endif
