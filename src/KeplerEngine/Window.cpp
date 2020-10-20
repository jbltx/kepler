//
// Created by Mickael Bonfill on 2020-10-12.
//

#include <KeplerEngine/Window.h>
#include <SDL2/SDL_vulkan.h>
#include <KeplerEngine/VulkanRenderer.h>

using namespace KeplerEngine;

///////////////////////////////////////////////////////////////////////////////

Window::Window(Window *parent)
    : m_renderer(nullptr)
    , m_window(nullptr)
    , m_vulkanInstance(nullptr)
{
    m_window = SDL_CreateWindow("Undefined",
                                SDL_WINDOWPOS_CENTERED,
                                SDL_WINDOWPOS_CENTERED,
                                800,
                                600,
                                SDL_WINDOW_VULKAN | SDL_WINDOW_ALLOW_HIGHDPI | SDL_WINDOW_RESIZABLE);
    m_renderer = createRenderer();
}

///////////////////////////////////////////////////////////////////////////////

Window::~Window()
{
    delete m_renderer;
    SDL_DestroyWindow(static_cast<SDL_Window*>(m_window));
}

///////////////////////////////////////////////////////////////////////////////

void Window::setTitle(const char *title)
{
    SDL_SetWindowTitle(static_cast<SDL_Window*>(m_window), title);
}

///////////////////////////////////////////////////////////////////////////////

const char *Window::title() const
{
    return SDL_GetWindowTitle(static_cast<SDL_Window*>(m_window));
}

///////////////////////////////////////////////////////////////////////////////

Extent2D Window::drawableSize() const
{
    int w = 0, h = 0;
    SDL_Vulkan_GetDrawableSize(static_cast<SDL_Window*>(m_window), &w, &h);
    return Extent2D(static_cast<float>(w), static_cast<float>(h));
}

///////////////////////////////////////////////////////////////////////////////

bool Window::isFullScreen() const
{
    uint32_t flags = SDL_GetWindowFlags(static_cast<SDL_Window*>(m_window));
    return (flags & SDL_WINDOW_FULLSCREEN) > 0;
}

///////////////////////////////////////////////////////////////////////////////

Vector2 Window::position() const
{
    int x = 0, y = 0;
    SDL_GetWindowPosition(static_cast<SDL_Window*>(m_window), &x, &y);
    return Vector2(static_cast<float>(x), static_cast<float>(y));
}

///////////////////////////////////////////////////////////////////////////////

void Window::setFullScreen(bool fullScreen)
{
    SDL_SetWindowFullscreen(static_cast<SDL_Window*>(m_window),
                            fullScreen ? SDL_WINDOW_FULLSCREEN : 0);
}

///////////////////////////////////////////////////////////////////////////////

void Window::setPosition(const Vector2 &position)
{
    int x = static_cast<int>(position.x);
    int y = static_cast<int>(position.y);
    SDL_SetWindowPosition(static_cast<SDL_Window*>(m_window), x, y);
}

///////////////////////////////////////////////////////////////////////////////

void Window::setSize(const Extent2D &size)
{
    int w = static_cast<int>(size.width);
    int h = static_cast<int>(size.height);
    SDL_SetWindowSize(static_cast<SDL_Window*>(m_window), w, h);
}

///////////////////////////////////////////////////////////////////////////////

Extent2D Window::size() const
{
    int w = 0, h = 0;
    SDL_GetWindowSize(static_cast<SDL_Window*>(m_window), &w, &h);
    return Extent2D(static_cast<float>(w), static_cast<float>(h));
}

///////////////////////////////////////////////////////////////////////////////

VulkanInstance *Window::vulkanInstance() const
{
    return m_vulkanInstance;
}

///////////////////////////////////////////////////////////////////////////////

VulkanRenderer *Window::createRenderer()
{
    return new VulkanRenderer(this);
}







/*std::vector<const char *> Window::vkExtNames() const
{
    std::vector<const char *> result;
    uint32_t count = 0;
    SDL_Vulkan_GetInstanceExtensions(static_cast<SDL_Window*>(m_window), &count, nullptr);
    if (count > 0)
    {
        result.resize(count);
        SDL_Vulkan_GetInstanceExtensions(static_cast<SDL_Window*>(m_window), &count, result.data());
    }
    return result;
}*/
