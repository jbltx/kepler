#include <KeplerEngine/Graphics/Window.h>
#include "WindowPrivate.h"

#include <KeplerEngine/Core/Logger.h>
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
    close();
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

std::vector<VkPhysicalDeviceProperties> Window::availablePhysicalDevices()
{
    return d->availablePhysicalDevices();
}

///////////////////////////////////////////////////////////////////////////////

void Window::close()
{
    if (d)
        d->destroy();
}

///////////////////////////////////////////////////////////////////////////////

Extent2D Window::devicePixelRatio() const
{
    float vdpi = 0, hdpi = 0, ddpi = 0;
    if (SDL_GetDisplayDPI(0, &ddpi, &hdpi, &vdpi) == 0)
        return Extent2D(hdpi, vdpi);
    
    return Extent2D(1,1);
}

///////////////////////////////////////////////////////////////////////////////

Extent2D Window::drawableSize() const noexcept
{
    int w = 0, h = 0; 
    SDL_Vulkan_GetDrawableSize(d->sdlWindow, &w, &h);
    return Extent2D(static_cast<float>(w), static_cast<float>(h));
}

///////////////////////////////////////////////////////////////////////////////

void Window::handleEvent(void* sdlEvent) noexcept
{
    d->processEvent(static_cast<SDL_Event*>(sdlEvent));
}

///////////////////////////////////////////////////////////////////////////////
 
void Window::hide() noexcept
{ 
    setVisible(false);
}

///////////////////////////////////////////////////////////////////////////////

VulkanInstance* Window::inst() const noexcept
{
    return d->inst;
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
    const int w = static_cast<int>(size.width());
    const int h = static_cast<int>(size.height());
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

std::vector<VkExtensionProperties> Window::supportedDeviceExtensions()
{
    return d->supportedDeviceExtensions();
}

///////////////////////////////////////////////////////////////////////////////

void Window::switchToRenderPipeline(IRenderPipeline* pipeline)
{
    d->switchToRenderPipeline(pipeline);
}

///////////////////////////////////////////////////////////////////////////////

uint32_t Window::wId() const noexcept
{
    return d->wId;
}

