#include "kepler/editor/native_view.hpp"

#if !defined(KEPLER_EDITOR_HEADLESS_ONLY)

#include <SDL3/SDL.h>

#if defined(__APPLE__)
#  import <Cocoa/Cocoa.h>
#endif

namespace kepler::editor {

void* get_native_view(SDL_Window* window) {
    if (!window) return nullptr;

#if defined(__APPLE__)
    SDL_PropertiesID props = SDL_GetWindowProperties(window);
    if (!props) return nullptr;
    NSWindow* ns_window = (__bridge NSWindow*)SDL_GetPointerProperty(
        props, SDL_PROP_WINDOW_COCOA_WINDOW_POINTER, nullptr);
    if (!ns_window) return nullptr;
    return (__bridge void*)[ns_window contentView];
#else
    // Linux/Windows: not yet wired (this branch only validates macOS).
    return nullptr;
#endif
}

void pin_native_view_to_right_edge(void* native_view) {
#if defined(__APPLE__)
    if (!native_view) return;
    NSView* view = (__bridge NSView*)native_view;
    // NSViewMinXMargin: left margin grows when parent grows → view stays right.
    // NSViewHeightSizable: view's height tracks parent's height.
    // Width stays at whatever it was created with.
    view.autoresizingMask = NSViewMinXMargin | NSViewHeightSizable;
#else
    (void)native_view;
#endif
}

} // namespace kepler::editor

#endif
