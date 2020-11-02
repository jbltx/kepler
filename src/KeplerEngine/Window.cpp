//
// Created by Mickael Bonfill on 2020-10-12.
//

#include <KeplerEngine/Window.h>
#include "WindowPrivate.h"

#include <KeplerEngine/VulkanRenderer.h>
#include <KeplerEngine/Logger.h>
#include <SDL2/SDL_vulkan.h>
#include <SDL2/SDL.h>

#include <thread>
#include <cassert>

using namespace KeplerEngine;

static const std::thread::id MAIN_THREAD_ID = std::this_thread::get_id();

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

std::vector<VkPhysicalDeviceProperties> Window::availablePhysicalDevices()
{
    if (!d->physDevs.empty() && !d->physDevProps.empty())
        return d->physDevProps;
    VulkanInstance* inst = d->inst;
    if (!inst) {
        LogWarn(LOG_CAT_VIDEO, "[Window] Attempted to call availablePhysicalDevices() without a QVulkanInstance");
        return d->physDevProps;
    }
    uint32_t count = 1;
    VkResult err = vkEnumeratePhysicalDevices(inst->vkInstance(), &count, nullptr);
    if (err != VK_SUCCESS) {
        LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to get physical device count: %d", err);
        return d->physDevProps;
    }
    LogDebugFormat(LOG_CAT_VIDEO, "%d physical device(s)", count);
    if (!count)
        return d->physDevProps;
    std::vector<VkPhysicalDevice> devs(count);
    err = vkEnumeratePhysicalDevices(inst->vkInstance(), &count, devs.data());
    if (err != VK_SUCCESS) {
        LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to enumerate physical devices: %d", err);
        return d->physDevProps;
    }
    d->physDevs = devs;
    d->physDevProps.resize(count);
    for (uint32_t i = 0; i < count; ++i) {
        VkPhysicalDeviceProperties* p = &d->physDevProps[i];
        vkGetPhysicalDeviceProperties(d->physDevs.at(i), p);
        LogDebugFormat(LOG_CAT_VIDEO, "Physical device [%d]: name '%s' version %d.%d.%d", i, p->deviceName,
            VK_VERSION_MAJOR(p->driverVersion), VK_VERSION_MINOR(p->driverVersion),
            VK_VERSION_PATCH(p->driverVersion));
    }
    return d->physDevProps;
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

void Window::frameReady()
{
    assert(std::this_thread::get_id() == MAIN_THREAD_ID);

    if (!d->framePending) {
        LogWarn(LOG_CAT_VIDEO, "[Window] frameReady() called without pending frame");
        return;
    }
    d->framePending = false;
    d->endFrame();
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

std::vector<VkExtensionProperties> Window::supportedDeviceExtensions()
{
    availablePhysicalDevices();
    if (d->physDevs.empty()) {
        LogWarn(LOG_CAT_VIDEO, "[Window] No physical devices found");
        return std::vector<VkExtensionProperties>();
    }
    VkPhysicalDevice physDev = d->physDevs.at(d->physDevIndex);
    if (d->supportedDevExtensions.find(physDev) != d->supportedDevExtensions.end())
        return d->supportedDevExtensions.at(physDev);
    uint32_t count = 0;
    VkResult err = vkEnumerateDeviceExtensionProperties(physDev, nullptr, &count, nullptr);
    if (err == VK_SUCCESS) {
        std::vector<VkExtensionProperties> extProps(count);
        err = vkEnumerateDeviceExtensionProperties(physDev, nullptr, &count, extProps.data());
        if (err == VK_SUCCESS) {
            Logger::debug(LOG_CAT_VIDEO, "Supported device extensions:\n");
            for (const VkExtensionProperties& prop : extProps) {
                Logger::debug(LOG_CAT_VIDEO, "- %s\n", prop.extensionName);
            }
            d->supportedDevExtensions[physDev] = extProps;
            return extProps;
        }
    }
    LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to query device extension count: %d", err);
    return std::vector<VkExtensionProperties>();
}

///////////////////////////////////////////////////////////////////////////////

Extent2D Window::size() const noexcept
{ 
    int w = 0, h = 0;
    SDL_GetWindowSize(d->sdlWindow, &w, &h);
    return Extent2D(static_cast<float>(w), static_cast<float>(h));
}

///////////////////////////////////////////////////////////////////////////////
 
VulkanInstance *Window::inst() const noexcept
{
    return d->inst;
}

///////////////////////////////////////////////////////////////////////////////

void Window::update()
{
    d->update();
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


