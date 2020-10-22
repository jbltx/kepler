//
// Created by Mickael Bonfill on 2020-10-12.
//

#include <KeplerEngine/Window.h>
#include "WindowPrivate.h"

#include <KeplerEngine/VulkanRenderer.h>
#include <KeplerEngine/VulkanDevice.h>
#include <SDL2/SDL_vulkan.h>
#include <SDL2/SDL.h>

using namespace KeplerEngine;

///////////////////////////////////////////////////////////////////////////////

Window::Window()
    : d(new WindowPrivate(this))
{
    
}

///////////////////////////////////////////////////////////////////////////////

Window::~Window()
{
    if (d)
        d->destroy();

    delete d;
}

///////////////////////////////////////////////////////////////////////////////

void Window::setTitle(const char *title)
{
    SDL_SetWindowTitle(d->sdlWindow, title);
}

///////////////////////////////////////////////////////////////////////////////

const char *Window::title() const
{
    return SDL_GetWindowTitle(d->sdlWindow);
}

///////////////////////////////////////////////////////////////////////////////

Extent2D Window::drawableSize() const
{
    int w = 0, h = 0;
    SDL_Vulkan_GetDrawableSize(d->sdlWindow, &w, &h);
    return Extent2D(static_cast<float>(w), static_cast<float>(h));
}

///////////////////////////////////////////////////////////////////////////////

void Window::hide()
{
    setVisible(false);
}

///////////////////////////////////////////////////////////////////////////////

bool Window::isFullScreen() const
{
    uint32_t flags = SDL_GetWindowFlags(d->sdlWindow);
    return (flags & SDL_WINDOW_FULLSCREEN) > 0;
}

///////////////////////////////////////////////////////////////////////////////

bool Window::isVisible() const
{
    return d->visible;
}

///////////////////////////////////////////////////////////////////////////////

Vector2 Window::position() const
{
    int x = 0, y = 0;
    SDL_GetWindowPosition(d->sdlWindow, &x, &y);
    return Vector2(static_cast<float>(x), static_cast<float>(y));
}

///////////////////////////////////////////////////////////////////////////////

void Window::setFullScreen(bool fullScreen)
{
    SDL_SetWindowFullscreen(d->sdlWindow,
                            fullScreen ? SDL_WINDOW_FULLSCREEN : 0);
}

///////////////////////////////////////////////////////////////////////////////

void Window::setPosition(const Vector2 &position)
{
    int x = static_cast<int>(position.x);
    int y = static_cast<int>(position.y);
    SDL_SetWindowPosition(d->sdlWindow, x, y);
}

///////////////////////////////////////////////////////////////////////////////

void Window::setSize(const Extent2D &size)
{
    int w = static_cast<int>(size.width);
    int h = static_cast<int>(size.height);
    SDL_SetWindowSize(d->sdlWindow, w, h);
}

///////////////////////////////////////////////////////////////////////////////

void Window::setVisible(bool visible)
{
    d->setVisible(visible);
}

///////////////////////////////////////////////////////////////////////////////

void Window::show()
{
    setVisible(true);
}

///////////////////////////////////////////////////////////////////////////////

Extent2D Window::size() const
{
    int w = 0, h = 0;
    SDL_GetWindowSize(d->sdlWindow, &w, &h);
    return Extent2D(static_cast<float>(w), static_cast<float>(h));
}

///////////////////////////////////////////////////////////////////////////////

VulkanInstance *Window::vulkanInstance() const
{
    return d->vulkanInstance;
}

///////////////////////////////////////////////////////////////////////////////

uint32_t Window::wId() const
{
    return d->wId;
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
    SDL_Vulkan_GetInstanceExtensions(d->sdlWindow, &count, nullptr);
    if (count > 0)
    {
        result.resize(count);
        SDL_Vulkan_GetInstanceExtensions(d->sdlWindow, &count, result.data());
    }
    return result;
}*/

