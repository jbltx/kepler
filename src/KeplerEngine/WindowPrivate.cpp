#include "WindowPrivate.h"

#include <KeplerEngine/VulkanRenderer.h>
#include <KeplerEngine/Application.h>
#include <KeplerEngine/Logger.h>
#include <SDL2/SDL.h>
#include <SDL2/SDL_vulkan.h>

#include <cassert>
#include <string>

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

    Application::s_windows.push_back(q);
}

///////////////////////////////////////////////////////////////////////////////


WindowPrivate::~WindowPrivate()
{ 
}

///////////////////////////////////////////////////////////////////////////////

bool WindowPrivate::beginFrame()
{
    /* Begin Frame */

    if (!dev || !swapChain)
        return true;

    // wait for the current concurrent frame to be available 
    // ("available" means all command from submitted command buffer are completed)
    devFuncs->vkWaitForFences(dev, 1, &inFlightFences[currentConcurrentFrame], VK_TRUE, UINT64_MAX);

    // retrieve the image index of the next swapchain image to render into
    VkResult result = devFuncs->vkAcquireNextImageKHR(
        dev, swapChain,
        UINT64_MAX, imageAvailableSemaphores[currentConcurrentFrame],
        VK_NULL_HANDLE, &imageIndex);

    // if an error appeared, recreate the swapchain
    if (result == VK_ERROR_OUT_OF_DATE_KHR || result == VK_SUBOPTIMAL_KHR)
    {
        recreateSwapChain();
        return false;
    }
    else
    {
        if (!checkDeviceLost(result))
        {
            LogWarnFormat(LOG_CAT_VIDEO, "[Window] Unable to acquire image: %d", result);
        }
        return false;
    }

    // if the fence associated to the image is not null, wait for it to be available
    if (imagesInFlight[imageIndex] != VK_NULL_HANDLE) {
        devFuncs->vkWaitForFences(dev, 1, &imagesInFlight[imageIndex], VK_TRUE, UINT64_MAX);
    }
    // assign the fence we have waited for earlier, as it is available for use now
    imagesInFlight[imageIndex] = inFlightFences[currentConcurrentFrame];

    if (commandBuffers[imageIndex])
    {
        devFuncs->vkFreeCommandBuffers(dev, cmdPool, 1, &commandBuffers[imageIndex]);
        commandBuffers[imageIndex] = VK_NULL_HANDLE;
    }

    VkCommandBufferAllocateInfo cmdBufInfo = {
        VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, 
        nullptr, 
        cmdPool, 
        VK_COMMAND_BUFFER_LEVEL_PRIMARY, 
        1 
    };

    VkResult err = devFuncs->vkAllocateCommandBuffers(dev, &cmdBufInfo, &commandBuffers[imageIndex]);
    if (err != VK_SUCCESS) {
        if (!checkDeviceLost(err))
            LogWarnFormat(LOG_CAT_VIDEO, "QVulkanWindow: Failed to allocate frame command buffer: %d", err);
        return false;
    }

    VkCommandBufferBeginInfo cmdBufBeginInfo = {
        VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO, 
        nullptr, 
        0, 
        nullptr 
    };
    err = devFuncs->vkBeginCommandBuffer(commandBuffers[imageIndex], &cmdBufBeginInfo);
    if (err != VK_SUCCESS) {
        if (!checkDeviceLost(err))
            LogWarnFormat(LOG_CAT_VIDEO, "QVulkanWindow: Failed to begin frame command buffer: %d", err);
        return false;
    }

    // get current timestamp
    //t currentTime = now();
    //deltaTime = currentTime - previousTime;
    //previousTime = currentTime;

    return true;
}

///////////////////////////////////////////////////////////////////////////////

bool WindowPrivate::checkDeviceLost(VkResult err)
{
    if (err == VK_ERROR_DEVICE_LOST) {
        LogWarn(LOG_CAT_VIDEO, "[Window] Device lost");
        //if (renderer)
        //    renderer->logicalDeviceLost();
        LogDebug(LOG_CAT_VIDEO, "Releasing all resources due to device lost");
        releaseSwapChain();
        reset();
        LogDebug(LOG_CAT_VIDEO, "Restarting");
        ensureStarted();
        return true;
    }
    return false;
}

///////////////////////////////////////////////////////////////////////////////

void WindowPrivate::destroy() noexcept
{ 
    releaseSwapChain();
    reset();

    SDL_DestroyWindow(sdlWindow);
}

///////////////////////////////////////////////////////////////////////////////

bool WindowPrivate::endFrame()
{
    /* End Frame */

    if (!dev || !swapChain)
        return true;

    // Finish the main command buffer
    VkResult err = devFuncs->vkEndCommandBuffer(commandBuffers[imageIndex]);
    if (err != VK_SUCCESS) {
        if (!checkDeviceLost(err))
            LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to end frame command buffer: %d", err);
        return false;
    }

    // prepare command buffer submission
    VkSubmitInfo submitInfo{};
    submitInfo.sType = VK_STRUCTURE_TYPE_SUBMIT_INFO;

    VkSemaphore waitSemaphores[] = { imageAvailableSemaphores[currentConcurrentFrame] };
    VkPipelineStageFlags waitStages[] = { VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT };
    submitInfo.waitSemaphoreCount = 1;
    submitInfo.pWaitSemaphores = waitSemaphores;
    submitInfo.pWaitDstStageMask = waitStages;

    submitInfo.commandBufferCount = 1;
    submitInfo.pCommandBuffers = &commandBuffers[imageIndex];

    VkSemaphore signalSemaphores[] = { renderFinishedSemaphores[currentConcurrentFrame] };
    submitInfo.signalSemaphoreCount = 1;
    submitInfo.pSignalSemaphores = signalSemaphores;

    // force reset the fence since its not reinitialized automatically
    devFuncs->vkResetFences(dev, 1, &inFlightFences[currentConcurrentFrame]);
    // submit the command buffer for this image
    err = devFuncs->vkQueueSubmit(gfxQueue, 1, &submitInfo, inFlightFences[currentConcurrentFrame]);
    if (err != VK_SUCCESS)
    {
        if (!checkDeviceLost(err))
        {
            LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to submit command buffer to graphics queue: %d", err);
            return false;
        }
        return true;
    }

    // prepare presentation submission
    VkPresentInfoKHR presentInfo{};
    presentInfo.sType = VK_STRUCTURE_TYPE_PRESENT_INFO_KHR;
    presentInfo.waitSemaphoreCount = 1;
    presentInfo.pWaitSemaphores = signalSemaphores;
    VkSwapchainKHR swapChains[] = { swapChain };
    presentInfo.swapchainCount = 1;
    presentInfo.pSwapchains = swapChains;
    presentInfo.pImageIndices = &imageIndex;

    err = devFuncs->vkQueuePresentKHR(presQueue, &presentInfo);
    if (err != VK_SUCCESS) {
        if (err == VK_ERROR_OUT_OF_DATE_KHR || err == VK_SUBOPTIMAL_KHR) {
            recreateSwapChain();
            return true;
        }
        else
        {
            if (!checkDeviceLost(err))
            {
                LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to present: %d", err);
                return false;
            }
        }
    }

    currentConcurrentFrame = (currentConcurrentFrame + 1) % Window::MAX_CONCURRENT_FRAME_COUNT;

    return true;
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

    inst = kApp->inst();

    if (!inst)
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

    /*if (!renderer)
        renderer = q->createRenderer();*/

    q->availablePhysicalDevices();

    if (physDevs.empty())
    {
        LogWarn(LOG_CAT_VIDEO, "[Window] No physical devices found");
        status = StatusFail;
        return;
    }

    if (physDevIndex < 0 || physDevIndex >= physDevs.size()) {
        LogWarn(LOG_CAT_VIDEO, "[Window] Invalid physical device index; defaulting to 0");
        physDevIndex = 0;
    }

    LogDebugFormat(LOG_CAT_VIDEO, "Using physical device [%d]", physDevIndex);

    /*if (renderer)
        renderer->preInitResources();*/

    VkPhysicalDevice physDev = physDevs.at(physDevIndex);
    uint32_t queueCount = 0;
    vkGetPhysicalDeviceQueueFamilyProperties(physDev, &queueCount, nullptr);
    std::vector<VkQueueFamilyProperties> queueFamilyProps(queueCount);
    vkGetPhysicalDeviceQueueFamilyProperties(physDev, &queueCount, queueFamilyProps.data());
    gfxQueueFamilyIdx = uint32_t(-1);
    presQueueFamilyIdx = uint32_t(-1);

    for (int i = 0; i < queueFamilyProps.size(); ++i) {
        const bool supportsPresent = inst->supportsPresent(physDev, i, q);
        LogDebugFormat(LOG_CAT_VIDEO, "queue family %d: flags=0x%x count=%d supportsPresent=%d", i,
            queueFamilyProps[i].queueFlags, queueFamilyProps[i].queueCount, supportsPresent);
        if (gfxQueueFamilyIdx == uint32_t(-1)
            && (queueFamilyProps[i].queueFlags & VK_QUEUE_GRAPHICS_BIT)
            && supportsPresent)
        {
            gfxQueueFamilyIdx = i;
            break;
        }
    }
    if (gfxQueueFamilyIdx != uint32_t(-1)) {
        presQueueFamilyIdx = gfxQueueFamilyIdx;
    }
    else {
        LogDebug(LOG_CAT_VIDEO, "No queue with graphics+present; trying separate queues");
        for (int i = 0; i < queueFamilyProps.size(); ++i) {
            if (gfxQueueFamilyIdx == uint32_t(-1) && (queueFamilyProps[i].queueFlags & VK_QUEUE_GRAPHICS_BIT))
                gfxQueueFamilyIdx = i;
            if (presQueueFamilyIdx == uint32_t(-1) && inst->supportsPresent(physDev, i, q))
                presQueueFamilyIdx = i;
            if (gfxQueueFamilyIdx != uint32_t(-1) && presQueueFamilyIdx != uint32_t(-1))
                break;
        }
    }
    if (gfxQueueFamilyIdx == uint32_t(-1)) {
        LogWarn(LOG_CAT_VIDEO, "[Window] No graphics queue family found");
        status = StatusFail;
        return;
    }
    if (presQueueFamilyIdx == uint32_t(-1)) {
        LogWarn(LOG_CAT_VIDEO, "[Window] No present queue family found");
        status = StatusFail;
        return;
    }

    LogDebugFormat(LOG_CAT_VIDEO, "Using queue families: graphics = %u present = %u", gfxQueueFamilyIdx, presQueueFamilyIdx);
    VkDeviceQueueCreateInfo queueInfo[2];
    const float prio[] = { 0 };
    memset(queueInfo, 0, sizeof(queueInfo));
    queueInfo[0].sType = VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO;
    queueInfo[0].queueFamilyIndex = gfxQueueFamilyIdx;
    queueInfo[0].queueCount = 1;
    queueInfo[0].pQueuePriorities = prio;
    if (gfxQueueFamilyIdx != presQueueFamilyIdx) 
    {
        queueInfo[1].sType = VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO;
        queueInfo[1].queueFamilyIndex = presQueueFamilyIdx;
        queueInfo[1].queueCount = 1;
        queueInfo[1].pQueuePriorities = prio;
    }

    // Filter out unsupported extensions in order to keep symmetry
    // with how VulkanInstance behaves. Add the swapchain extension.
    std::vector<const char*> devExts;
    std::vector<VkExtensionProperties> supportedExtensions = q->supportedDeviceExtensions();
    std::vector<std::string> reqExts = { //todo(jbltx) Make it public
        VK_KHR_MAINTENANCE1_EXTENSION_NAME 
    };
    reqExts.push_back(VK_KHR_SWAPCHAIN_EXTENSION_NAME);
    for (const std::string & ext : reqExts) 
    {
        bool found = false;
        for (const auto & supportedExtension : supportedExtensions)
        {
            if (ext == supportedExtension.extensionName)
            {
                found = true;
                break;
            }
        }
        if (found)
        {
            devExts.push_back(ext.c_str());
        }
    }
    Logger::debug(LOG_CAT_VIDEO, "Enabling device extensions:\n");
    for (const char* devExt : devExts)
    {
        Logger::debug(LOG_CAT_VIDEO, "- %s\n", devExt);
    }
    VkDeviceCreateInfo devInfo;
    memset(&devInfo, 0, sizeof(devInfo));
    devInfo.sType = VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO;
    devInfo.queueCreateInfoCount = gfxQueueFamilyIdx == presQueueFamilyIdx ? 1 : 2;
    devInfo.pQueueCreateInfos = queueInfo;
    devInfo.enabledExtensionCount = devExts.size();
    devInfo.ppEnabledExtensionNames = devExts.data();

    VkResult err = vkCreateDevice(physDev, &devInfo, nullptr, &dev);
    if (err == VK_ERROR_DEVICE_LOST) {
        //todo(jbltx) Handle this error
        return;
    }
    if (err != VK_SUCCESS) {
        LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to create device: %d", err);
        status = StatusFail;
        return;
    }

    devFuncs = inst->deviceFunctions(dev);
    assert(devFuncs);

    devFuncs->vkGetDeviceQueue(dev, gfxQueueFamilyIdx, 0, &gfxQueue);
    if (gfxQueueFamilyIdx == presQueueFamilyIdx)
        presQueue = gfxQueue;
    else
        devFuncs->vkGetDeviceQueue(dev, presQueueFamilyIdx, 0, &presQueue);



    //

    /*if (renderer)
        renderer->initResources();*/

    status = StatusDeviceReady;
}

///////////////////////////////////////////////////////////////////////////////

void WindowPrivate::processEvent(const SDL_Event* event)
{
    if (event->type == SDL_WINDOWEVENT && event->window.windowID == wId)
    {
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
#ifndef NDEBUG
            reset();
#endif // !NDEBUG
            break;
        }
        case SDL_WINDOWEVENT_CLOSE: {
            visible = false;
            tryQuit();
            break;
        }
        default:
            break;
        }
    }
}

///////////////////////////////////////////////////////////////////////////////


void WindowPrivate::recreateSwapChain() noexcept
{
    VkSwapchainKHR oldSwapChain = swapChain;
    VkSwapchainKHR newSwapChain = VK_NULL_HANDLE;

    //todo(jbltx) create newSwapChain here

    if (oldSwapChain)
        releaseSwapChain();
    swapChain = newSwapChain;

    /*if (renderer)
        renderer->initSwapChainResources();*/

    status = StatusReady;
}

///////////////////////////////////////////////////////////////////////////////


void WindowPrivate::releaseSwapChain() noexcept
{
    if (!dev /*|| !swapChain*/)
        return;
    
    devFuncs->vkDeviceWaitIdle(dev);

    // delete everything backwards here

    /*if (renderer) {
        renderer->releaseSwapChainResources();
        devFuncs->vkDeviceWaitIdle(dev);
    }*/

    if (status == StatusReady)
        status = StatusDeviceReady;
}

///////////////////////////////////////////////////////////////////////////////

void WindowPrivate::reset() noexcept
{
    if (!dev) // do not rely on 'status', a half done init must be cleaned properly too
        return;

    LogDebug(LOG_CAT_VIDEO, "[Window] reset");
    devFuncs->vkDeviceWaitIdle(dev);
    /*if (renderer) {
        renderer->releaseResources();
        devFuncs->vkDeviceWaitIdle(dev);
    }*/

    // todo(jbltx) destroy command pool, render pass etc here

    if (dev) {
        devFuncs->vkDestroyDevice(dev, nullptr);
        delete devFuncs;
        devFuncs = nullptr;
        dev = VK_NULL_HANDLE;
    }

    if (surface)
    {
        vkDestroySurfaceKHR(inst->vkInstance(), surface, nullptr);
        surface = VK_NULL_HANDLE;
    }
    
    status = StatusUninitialized;
}

///////////////////////////////////////////////////////////////////////////////

void WindowPrivate::setVisible(bool visible) noexcept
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

///////////////////////////////////////////////////////////////////////////////

void WindowPrivate::tryQuit() noexcept
{
    bool allClosed = true;
    for (Window* window : Application::s_windows)
    {
        if (window->isVisible())
        {
            allClosed = false;
            break;
        }
    }
    if (allClosed)
    {
        kApp->quit();
    }
}

///////////////////////////////////////////////////////////////////////////////

bool WindowPrivate::update()
{
    //todo(jbltx) fill the command buffer here
    return true;
}
