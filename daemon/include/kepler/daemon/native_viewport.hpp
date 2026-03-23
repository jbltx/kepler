#pragma once

#include "kepler/core/types.hpp"

namespace kepler::daemon {

/// Screen-space bounds for positioning a native child window.
struct ViewportBounds {
    i32 x = 0;
    i32 y = 0;
    u32 width = 0;
    u32 height = 0;
};

/// Platform abstraction for embedding a rendering surface inside an external window.
///
/// Creates a native child window (NSView on macOS, HWND on Windows) parented to an
/// Electron BrowserWindow. The child window serves as a Vulkan rendering surface.
class NativeViewport {
public:
    NativeViewport() = default;
    ~NativeViewport();

    NativeViewport(const NativeViewport&) = delete;
    NativeViewport& operator=(const NativeViewport&) = delete;

    /// Create a child window inside the given parent window handle (from Electron).
    bool attach(void* parent_window_handle, const ViewportBounds& bounds);

    /// Resize/reposition the child window.
    void resize(const ViewportBounds& bounds);

    /// Destroy the child window.
    void detach();

    /// Get the native handle for Vulkan surface creation (NSView* or HWND).
    [[nodiscard]] void* native_handle() const { return child_handle_; }

    [[nodiscard]] bool is_attached() const { return child_handle_ != nullptr; }

    [[nodiscard]] const ViewportBounds& bounds() const { return bounds_; }

private:
    void* parent_handle_ = nullptr;
    void* child_handle_ = nullptr;
    ViewportBounds bounds_{};
};

} // namespace kepler::daemon
