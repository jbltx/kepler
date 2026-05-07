#pragma once

// CefRenderHandler implementation for windowless (off-screen) CEF browsers.
// CEF renders the React tree into a memory buffer and hands it to us via
// OnPaint; the editor's main loop uploads the latest paint into a Vulkan
// texture and composites it over the scene with an alpha-blended quad.

#if defined(KEPLER_HAS_CEF)

#include "include/cef_render_handler.h"

#include <cstdint>
#include <mutex>
#include <vector>

namespace kepler::editor {

class KeplerRenderHandler : public CefRenderHandler {
public:
    KeplerRenderHandler() = default;

    /// Tell CEF the size of the surface to render into. `view_w` / `view_h`
    /// are in CSS pixels (logical); `dpr` is the device pixel ratio. CEF will
    /// emit OnPaint at `view_w * dpr` x `view_h * dpr` framebuffer pixels.
    void set_view_size(int view_w, int view_h, float dpr);

    /// Snapshot of the most recently received OnPaint frame. `dirty == false`
    /// means no new paint has arrived since the previous take.
    struct PaintFrame {
        std::vector<std::uint8_t> bgra;
        int w = 0;
        int h = 0;
        bool dirty = false;
    };
    PaintFrame take_latest_paint();

    // CefRenderHandler:
    void GetViewRect(CefRefPtr<CefBrowser> browser, CefRect& rect) override;
    bool GetScreenInfo(CefRefPtr<CefBrowser> browser, CefScreenInfo& info) override;
    bool GetScreenPoint(CefRefPtr<CefBrowser> browser,
                        int view_x, int view_y,
                        int& screen_x, int& screen_y) override;
    void OnPaint(CefRefPtr<CefBrowser> browser,
                 PaintElementType type,
                 const RectList& dirty,
                 const void* buffer,
                 int width, int height) override;

private:
    mutable std::mutex mu_;
    PaintFrame latest_;
    int view_w_ = 1;
    int view_h_ = 1;
    float dpr_ = 1.0f;

    IMPLEMENT_REFCOUNTING(KeplerRenderHandler);
};

} // namespace kepler::editor

#endif // KEPLER_HAS_CEF
