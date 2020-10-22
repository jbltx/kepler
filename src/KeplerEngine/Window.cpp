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
    : d(new WindowPrivate(this)) //todo(jbltx) Use custom allocator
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
 
void Window::setTitle(const char *title) noexcept
{
    SDL_SetWindowTitle(d->sdlWindow, title);
}

///////////////////////////////////////////////////////////////////////////////

const char *Window::title() const noexcept
{
    return SDL_GetWindowTitle(d->sdlWindow);
}

///////////////////////////////////////////////////////////////////////////////

Extent2D Window::drawableSize() const noexcept
{
    int w = 0, h = 0; 
    SDL_Vulkan_GetDrawableSize(d->sdlWindow, &w, &h);
    return Extent2D(static_cast<float>(w), static_cast<float>(h));
}

///////////////////////////////////////////////////////////////////////////////
 
void Window::hide() noexcept
{ 
    setVisible(false);
}

///////////////////////////////////////////////////////////////////////////////

bool Window::isFullScreen() const noexcept
{
    const uint32_t flags = SDL_GetWindowFlags(d->sdlWindow);
    return (flags & SDL_WINDOW_FULLSCREEN) > 0;
}

///////////////////////////////////////////////////////////////////////////////

bool Window::isVisible() const noexcept
{
    return d->visible;
}

///////////////////////////////////////////////////////////////////////////////

Vector2 Window::position() const noexcept
{ 
    int x = 0, y = 0;
    SDL_GetWindowPosition(d->sdlWindow, &x, &y);
    return Vector2(static_cast<float>(x), static_cast<float>(y));
}

///////////////////////////////////////////////////////////////////////////////

void Window::setFullScreen(bool fullScreen) noexcept
{
    SDL_SetWindowFullscreen(d->sdlWindow,
                            fullScreen ? SDL_WINDOW_FULLSCREEN : 0);
}

///////////////////////////////////////////////////////////////////////////////

void Window::setPosition(const Vector2 &position) noexcept
{
    const int x = static_cast<int>(position.x);
    const int y = static_cast<int>(position.y);
    SDL_SetWindowPosition(d->sdlWindow, x, y);
}

///////////////////////////////////////////////////////////////////////////////

void Window::setSize(const Extent2D &size) noexcept
{
    const int w = static_cast<int>(size.width);
    const int h = static_cast<int>(size.height);
    SDL_SetWindowSize(d->sdlWindow, w, h);
}

///////////////////////////////////////////////////////////////////////////////

void Window::setVisible(bool visible) noexcept
{ 
    d->setVisible(visible);
}

///////////////////////////////////////////////////////////////////////////////

void Window::show() noexcept
{
    setVisible(true);
}

///////////////////////////////////////////////////////////////////////////////

Extent2D Window::size() const noexcept
{ 
    int w = 0, h = 0;
    SDL_GetWindowSize(d->sdlWindow, &w, &h);
    return Extent2D(static_cast<float>(w), static_cast<float>(h));
}

///////////////////////////////////////////////////////////////////////////////
 
VulkanInstance *Window::vulkanInstance() const noexcept
{
    return d->vulkanInstance;
}

///////////////////////////////////////////////////////////////////////////////

uint32_t Window::wId() const noexcept
{
    return d->wId;
}

///////////////////////////////////////////////////////////////////////////////

VulkanRenderer *Window::createRenderer()
{
    return new VulkanRenderer(this); //todo(jbltx) Use custom allocator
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

