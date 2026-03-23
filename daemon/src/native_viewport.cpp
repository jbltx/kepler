#include "kepler/daemon/native_viewport.hpp"
#include "kepler/core/log.hpp"

#if defined(__APPLE__)
#include <objc/objc.h>
#include <objc/message.h>
#include <objc/runtime.h>
#endif

#if defined(_WIN32)
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#endif

namespace kepler::daemon {

NativeViewport::~NativeViewport() {
    if (is_attached()) {
        detach();
    }
}

bool NativeViewport::attach(void* parent_window_handle, const ViewportBounds& bounds) {
    if (is_attached()) {
        Log::write(LogLevel::Warn, "NativeViewport", "Already attached — detach first");
        return false;
    }

    if (!parent_window_handle) {
        Log::write(LogLevel::Error, "NativeViewport", "Null parent window handle");
        return false;
    }

    parent_handle_ = parent_window_handle;
    bounds_ = bounds;

#if defined(__APPLE__)
    // Create an NSView as a subview of the parent NSView.
    // The parent handle from Electron is the NSView* backing the BrowserWindow.
    auto* parent_view = reinterpret_cast<id>(parent_window_handle);

    // NSView* child = [[NSView alloc] initWithFrame:NSMakeRect(x, y, w, h)]
    Class nsview_class = objc_getClass("NSView");
    id child = reinterpret_cast<id (*)(Class, SEL)>(objc_msgSend)(
        nsview_class, sel_registerName("alloc"));

    struct CGRect { struct { double x, y; } origin; struct { double w, h; } size; };
    CGRect frame = {{static_cast<double>(bounds.x), static_cast<double>(bounds.y)},
                    {static_cast<double>(bounds.width), static_cast<double>(bounds.height)}};

    child = reinterpret_cast<id (*)(id, SEL, CGRect)>(objc_msgSend)(
        child, sel_registerName("initWithFrame:"), frame);

    // [child setWantsLayer:YES] — required for Vulkan/Metal rendering
    reinterpret_cast<void (*)(id, SEL, BOOL)>(objc_msgSend)(
        child, sel_registerName("setWantsLayer:"), YES);

    // [parentView addSubview:child]
    reinterpret_cast<void (*)(id, SEL, id)>(objc_msgSend)(
        parent_view, sel_registerName("addSubview:"), child);

    child_handle_ = reinterpret_cast<void*>(child);

    Log::write(LogLevel::Info, "NativeViewport",
               "Attached macOS child NSView at (" + std::to_string(bounds.x) + ", " +
               std::to_string(bounds.y) + ") size " + std::to_string(bounds.width) + "x" +
               std::to_string(bounds.height));
    return true;

#elif defined(_WIN32)
    // Create a child HWND inside the parent HWND from Electron.
    static bool class_registered = false;
    if (!class_registered) {
        WNDCLASSEXW wc = {};
        wc.cbSize = sizeof(WNDCLASSEXW);
        wc.lpfnWndProc = DefWindowProcW;
        wc.hInstance = GetModuleHandleW(nullptr);
        wc.lpszClassName = L"KeplerViewport";
        RegisterClassExW(&wc);
        class_registered = true;
    }

    HWND parent_hwnd = reinterpret_cast<HWND>(parent_window_handle);
    HWND child_hwnd = CreateWindowExW(
        0, L"KeplerViewport", L"",
        WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
        bounds.x, bounds.y,
        static_cast<int>(bounds.width), static_cast<int>(bounds.height),
        parent_hwnd, nullptr, GetModuleHandleW(nullptr), nullptr);

    if (!child_hwnd) {
        Log::write(LogLevel::Error, "NativeViewport", "Failed to create child HWND");
        return false;
    }

    child_handle_ = reinterpret_cast<void*>(child_hwnd);

    Log::write(LogLevel::Info, "NativeViewport",
               "Attached Windows child HWND at (" + std::to_string(bounds.x) + ", " +
               std::to_string(bounds.y) + ") size " + std::to_string(bounds.width) + "x" +
               std::to_string(bounds.height));
    return true;

#else
    Log::write(LogLevel::Error, "NativeViewport", "Platform not supported");
    return false;
#endif
}

void NativeViewport::resize(const ViewportBounds& bounds) {
    if (!is_attached()) {
        return;
    }

    bounds_ = bounds;

#if defined(__APPLE__)
    auto* child = reinterpret_cast<id>(child_handle_);
    struct CGRect { struct { double x, y; } origin; struct { double w, h; } size; };
    CGRect frame = {{static_cast<double>(bounds.x), static_cast<double>(bounds.y)},
                    {static_cast<double>(bounds.width), static_cast<double>(bounds.height)}};

    reinterpret_cast<void (*)(id, SEL, CGRect)>(objc_msgSend)(
        child, sel_registerName("setFrame:"), frame);

#elif defined(_WIN32)
    HWND child_hwnd = reinterpret_cast<HWND>(child_handle_);
    MoveWindow(child_hwnd, bounds.x, bounds.y,
               static_cast<int>(bounds.width), static_cast<int>(bounds.height), TRUE);
#endif
}

void NativeViewport::detach() {
    if (!is_attached()) {
        return;
    }

#if defined(__APPLE__)
    auto* child = reinterpret_cast<id>(child_handle_);
    // [child removeFromSuperview]
    reinterpret_cast<void (*)(id, SEL)>(objc_msgSend)(
        child, sel_registerName("removeFromSuperview"));
    // [child release]
    reinterpret_cast<void (*)(id, SEL)>(objc_msgSend)(
        child, sel_registerName("release"));

#elif defined(_WIN32)
    HWND child_hwnd = reinterpret_cast<HWND>(child_handle_);
    DestroyWindow(child_hwnd);
#endif

    child_handle_ = nullptr;
    parent_handle_ = nullptr;
    bounds_ = {};

    Log::write(LogLevel::Info, "NativeViewport", "Detached native viewport");
}

} // namespace kepler::daemon
