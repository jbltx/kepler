#include "kepler/editor/render_handler.hpp"

#if defined(KEPLER_HAS_CEF)

#include <cstring>

namespace kepler::editor {

void KeplerRenderHandler::set_view_size(int view_w, int view_h, float dpr) {
    std::scoped_lock lk(mu_);
    view_w_ = view_w > 0 ? view_w : 1;
    view_h_ = view_h > 0 ? view_h : 1;
    dpr_ = dpr > 0.0f ? dpr : 1.0f;
}

KeplerRenderHandler::PaintFrame KeplerRenderHandler::take_latest_paint() {
    std::scoped_lock lk(mu_);
    PaintFrame out;
    if (latest_.dirty) {
        out = std::move(latest_);
        latest_ = PaintFrame{};
    }
    return out;
}

void KeplerRenderHandler::GetViewRect(CefRefPtr<CefBrowser>, CefRect& rect) {
    std::scoped_lock lk(mu_);
    rect.x = 0;
    rect.y = 0;
    rect.width  = view_w_;
    rect.height = view_h_;
}

bool KeplerRenderHandler::GetScreenInfo(CefRefPtr<CefBrowser>, CefScreenInfo& info) {
    std::scoped_lock lk(mu_);
    info.device_scale_factor = dpr_;
    info.depth = 24;
    info.depth_per_component = 8;
    info.is_monochrome = false;
    info.rect.x = 0;
    info.rect.y = 0;
    info.rect.width  = view_w_;
    info.rect.height = view_h_;
    info.available_rect = info.rect;
    return true;
}

bool KeplerRenderHandler::GetScreenPoint(CefRefPtr<CefBrowser>,
                                          int view_x, int view_y,
                                          int& screen_x, int& screen_y) {
    // No popups for v1; report 1:1 mapping. CEF uses this only to position
    // popup widgets (dropdowns); without it they spawn at the origin.
    screen_x = view_x;
    screen_y = view_y;
    return true;
}

void KeplerRenderHandler::OnPaint(CefRefPtr<CefBrowser>,
                                   PaintElementType type,
                                   const RectList& /*dirty*/,
                                   const void* buffer,
                                   int width, int height) {
    if (type != PET_VIEW) return;  // popups deferred to a future iteration
    if (!buffer || width <= 0 || height <= 0) return;

    const std::size_t byte_count =
        static_cast<std::size_t>(width) * static_cast<std::size_t>(height) * 4;

    std::scoped_lock lk(mu_);
    latest_.bgra.resize(byte_count);
    std::memcpy(latest_.bgra.data(), buffer, byte_count);
    latest_.w = width;
    latest_.h = height;
    latest_.dirty = true;
}

} // namespace kepler::editor

#endif // KEPLER_HAS_CEF
