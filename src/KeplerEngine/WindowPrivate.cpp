#include "WindowPrivate.h"

#include <KeplerEngine/VulkanDevice.h>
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
    releaseSwapChain();
    vulkanDevice->reset();

    if (surface)
    {
        vkDestroySurfaceKHR(vulkanInstance->vkInstance(), surface, nullptr);
        surface = VK_NULL_HANDLE;
    }

    status = StatusUninitialized;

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

    LogInfo(LOG_CAT_VIDEO, "Window initialization");

    vulkanInstance = kApp()->vulkanInstance();

    if (!vulkanInstance)
    {
        LogWarn(LOG_CAT_VIDEO, "Attempted to initialize Window without a VulkanInstance");
        status = StatusFailRetry;
        return;
    }

    if (!surface)
    {
        surface = VulkanInstance::surfaceForWindow(q);
        if (surface == VK_NULL_HANDLE)
        {
            LogError(LOG_CAT_VIDEO, "Failed to retrieve Vulkan surface for window");
            status = StatusFailRetry;
            return;
        }
    }

    if (!vulkanDevice)
        vulkanDevice = new VulkanDevice(vulkanInstance);

    vulkanDevice->setExtensions({
        VK_KHR_SWAPCHAIN_EXTENSION_NAME,
        //VK_KHR_MULTIVIEW_EXTENSION_NAME,
        VK_KHR_MAINTENANCE1_EXTENSION_NAME,
    });
    vulkanDevice->setReferenceSurface(surface);
    vulkanDevice->supportedPhysicalDevices();
    vulkanDevice->setPhysicalDeviceIndex(0); //todo(jbltx) Check first if this is valid
    if (!vulkanDevice->create())
    {
        LogError(LOG_CAT_VIDEO, "Unable to create VulkanDevice object");
        status = StatusFail;
        return;
    }

    if (!renderer)
        renderer = q->createRenderer();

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
        LogInfoFormat(LOG_CAT_VIDEO, "Reset Vulkan resources for window %d", wId);
        vulkanDevice->reset();
        status = StatusUninitialized;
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
