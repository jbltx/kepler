//
// Created by Mickael Bonfill on 2020-10-12.
//

#include <KeplerEngine/Window.h>
#include <SDL2/SDL.h>
#include <SDL2/SDL_vulkan.h>

using namespace KeplerEngine;

Window::Window(Window *parent)
    : m_renderer(nullptr)
    , m_window(nullptr)
{
    m_window = SDL_CreateWindow("Undefined",
                                SDL_WINDOWPOS_CENTERED,
                                SDL_WINDOWPOS_CENTERED,
                                800,
                                600,
                                SDL_WINDOW_VULKAN);
}
Window::~Window()
{
    SDL_DestroyWindow(static_cast<SDL_Window*>(m_window));
}
Renderer *Window::renderer() const
{
    return m_renderer;
}
void Window::setRenderer(Renderer *renderer)
{
    m_renderer = renderer;
}
void Window::setTitle(const char *title)
{
    SDL_SetWindowTitle(static_cast<SDL_Window*>(m_window), title);
}
const char *Window::title() const
{
    return SDL_GetWindowTitle(static_cast<SDL_Window*>(m_window));
}
Extent2D Window::drawableSize() const
{
    int w = 0, h = 0;
    SDL_Vulkan_GetDrawableSize(static_cast<SDL_Window*>(m_window), &w, &h);
    return Extent2D(static_cast<float>(w), static_cast<float>(h));
}
bool Window::isFullscreen() const
{
    uint32_t flags = SDL_GetWindowFlags(static_cast<SDL_Window*>(m_window));
    return (flags & SDL_WINDOW_FULLSCREEN) > 0;
}
Vector2 Window::position() const
{
    int x = 0, y = 0;
    SDL_GetWindowPosition(static_cast<SDL_Window*>(m_window), &x, &y);
    return Vector2(static_cast<float>(x), static_cast<float>(y));
}
void Window::setFullScreen(bool fullScreen)
{
    SDL_SetWindowFullscreen(static_cast<SDL_Window*>(m_window),
                            fullScreen ? SDL_WINDOW_FULLSCREEN : 0);
}
void Window::setPosition(const Vector2 &position)
{
    int x = static_cast<int>(position.x);
    int y = static_cast<int>(position.y);
    SDL_SetWindowPosition(static_cast<SDL_Window*>(m_window), x, y);
}
void Window::setSize(const Extent2D &size)
{
    int w = static_cast<int>(size.width);
    int h = static_cast<int>(size.height);
    SDL_SetWindowSize(static_cast<SDL_Window*>(m_window), w, h);
}
Extent2D Window::size() const
{
    int w = 0, h = 0;
    SDL_GetWindowSize(static_cast<SDL_Window*>(m_window), &w, &h);
    return Extent2D(static_cast<float>(w), static_cast<float>(h));
}
