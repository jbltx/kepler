#include "WindowPrivate.h"

#include <KeplerEngine/VulkanInstance.h>
#include <KeplerEngine/Application.h>
#include <KeplerEngine/Logger.h>
#include <SDL2/SDL.h>
#include <SDL2/SDL_vulkan.h>

#include <cassert>

using namespace KeplerEngine;

///////////////////////////////////////////////////////////////////////////////

WindowPrivate::WindowPrivate(Window *window)
    : q(window)
{
    sdlWindow = SDL_CreateWindow("Undefined",
        SDL_WINDOWPOS_CENTERED,
        SDL_WINDOWPOS_CENTERED,
        800,
        600,
        SDL_WINDOW_VULKAN |
        SDL_WINDOW_ALLOW_HIGHDPI |
        SDL_WINDOW_RESIZABLE |
        SDL_WINDOW_HIDDEN);

    wId = SDL_GetWindowID(sdlWindow);
    Application::windowList.push_back(q);
}

///////////////////////////////////////////////////////////////////////////////


WindowPrivate::~WindowPrivate()
{
}

///////////////////////////////////////////////////////////////////////////////

void WindowPrivate::destroy()
{
    q->setVisible(false);

    if (surface)
    {
        VkSurfaceKHR remainingSurface = surface;
        reset();
        vkDestroySurfaceKHR(vulkanInstance->vkInstance(), remainingSurface, nullptr);
    }

    SDL_DestroyWindow(sdlWindow);
}

///////////////////////////////////////////////////////////////////////////////

void WindowPrivate::ensureStarted()
{
    if (status == StatusFailRetry)
    {
        status = StatusUninitialized;
    }
    if (status == StatusUninitialized)
    {
        init();
        if (status == StatusDeviceReady)
        {
            recreateSwapChain();
        }
    }
}

///////////////////////////////////////////////////////////////////////////////

void WindowPrivate::init()
{
    assert(status == StatusUninitialized);

    LogTrace(Logger::Category::VIDEO, "Window initialization");

    vulkanInstance = kApp()->vulkanInstance();

    if (!vulkanInstance)
    {
        LogWarn(LOG_CAT_VIDEO, "Attempted to initialize Window without a VulkanInstance");
        status = StatusFailRetry;
        return;
    }

    if (!renderer)
        renderer = q->createRenderer();
    
    surface = VulkanInstance::surfaceForWindow(q);
    if (surface == VK_NULL_HANDLE)
    {
        LogWarn(LOG_CAT_VIDEO, "Failed to retrieve Vulkan surface for window");
        status = StatusFailRetry;
        return;
    }

    //todo(jbltx) choose physical device

    //q->availablePhysicalDevices();

    //if (physDevs.isEmpty()) {
    //    qWarning("QVulkanWindow: No physical devices found");
    //    status = StatusFail;
    //    return;
    //}
    //if (physDevIndex < 0 || physDevIndex >= physDevs.count()) {
    //    qWarning("QVulkanWindow: Invalid physical device index; defaulting to 0");
    //    physDevIndex = 0;
    //}
    //qCDebug(lcGuiVk, "Using physical device [%d]", physDevIndex);

    ////todo(jbltx) create logical device
    //status = StatusFail;

    // volkLoadDevice(device);

    status = StatusDeviceReady;
}

///////////////////////////////////////////////////////////////////////////////

void WindowPrivate::processEvent(SDL_Event* event)
{
    assert(event->type == SDL_WINDOWEVENT);
    switch (event->window.event)
    {
    case SDL_WINDOWEVENT_EXPOSED:
    case SDL_WINDOWEVENT_SHOWN:
    case SDL_WINDOWEVENT_MAXIMIZED:
    case SDL_WINDOWEVENT_RESTORED: {
        visible = true;
        ensureStarted();
        break;
    }
    case SDL_WINDOWEVENT_MINIMIZED:
    case SDL_WINDOWEVENT_HIDDEN: {
        visible = false;
        releaseSwapChain();
        reset();
        break;
    }
    case SDL_WINDOWEVENT_CLOSE: {
        SDL_Event event;
        event.type = SDL_QUIT;
        SDL_PushEvent(&event);
        break;
    }
    default:
        break;
    }
}

///////////////////////////////////////////////////////////////////////////////


void WindowPrivate::recreateSwapChain()
{
    // VkSwapchainKHR oldSwapChain = swapChain;
    // create newSwapChain
    // if (oldSwapChain)
    //    releaseSwapChain();
    // swapChain = newSwapChain;

    status = StatusReady;
}

///////////////////////////////////////////////////////////////////////////////


void WindowPrivate::releaseSwapChain()
{
    //if (!dev || !swapChain)
    //    return;
    //vkDeviceWaitIdle(dev);

    // delete everything backwards

    if (status == StatusReady)
        status = StatusDeviceReady;
}

///////////////////////////////////////////////////////////////////////////////

void WindowPrivate::reset()
{
    // if(!dev) return;

    LogTraceFormat(LOG_CAT_VIDEO, "Reset Vulkan resources for window %d", wId);

    // todo : reset all vulkan related objects

    // volkLoadDevice(nullptr); ???

    if (surface)
    {
        //vkDestroySurfaceKHR(vulkanInstance->vkInstance(), surface, nullptr); ???
        surface = VK_NULL_HANDLE;
    }

    status = StatusUninitialized;
}

///////////////////////////////////////////////////////////////////////////////

void WindowPrivate::setVisible(bool visible)
{
    if (this->visible != visible)
    {
        this->visible = visible;
        if (visible)
            SDL_ShowWindow(sdlWindow);
        else
            SDL_HideWindow(sdlWindow);
    }
}
