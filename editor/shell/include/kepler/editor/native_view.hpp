#pragma once

// Bridge between SDL3's window abstraction and the platform-specific window
// handle types CEF expects (NSView* on macOS, HWND on Windows, X Window on
// Linux). Implementations live in platform-specific files.

struct SDL_Window;

namespace kepler::editor {

/// Get the platform-specific window handle CEF wants for SetAsChild.
/// Returns the NSView* (macOS), HWND (Windows), or X Window (Linux).
/// Returns nullptr if the window handle isn't available on this platform yet.
void* get_native_view(SDL_Window* window);

/// Configure a child NSView so it stays anchored to the right edge with fixed
/// width and growing height as the parent resizes. macOS-only; no-op elsewhere.
void pin_native_view_to_right_edge(void* native_view);

} // namespace kepler::editor
