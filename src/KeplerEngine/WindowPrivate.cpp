#include "WindowPrivate.h"

#include <KeplerEngine/VulkanRenderer.h>
#include <KeplerEngine/Application.h>
#include <KeplerEngine/Logger.h>
#include <KeplerEngine/IRenderPipeline.h>
#include <SDL2/SDL.h>
#include <SDL2/SDL_vulkan.h>

#include <cassert>
#include <string>
#include <thread>

using namespace KeplerEngine;

static const std::thread::id MAIN_THREAD_ID = std::this_thread::get_id();

static inline VkDeviceSize aligned(VkDeviceSize v, VkDeviceSize byteAlign)
{
    return (v + byteAlign - 1) & ~(byteAlign - 1);
}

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

void WindowPrivate::beginFrame()
{
    if (!dev || !swapChain || framePending)
        return;

    if (/*q->size() * q->devicePixelRatio()*/ q->drawableSize() != swapChainImageSize) {
        recreateSwapChain();
        if (!swapChain)
            return;
    }

    FrameResources& frame(frameRes[currentFrame]);

    if (!frame.imageAcquired)
    {
        if (frame.fenceWaitable) 
        {
            devFuncs->vkWaitForFences(dev, 1, &frame.fence, VK_TRUE, UINT64_MAX);
            devFuncs->vkResetFences(dev, 1, &frame.fence);
            frame.fenceWaitable = false;
        }

        VkResult err = vkAcquireNextImageKHR(dev, swapChain, UINT64_MAX,
            frame.imageSem, frame.fence, &currentImage);

        if (err == VK_SUCCESS || err == VK_SUBOPTIMAL_KHR) 
        {
            frame.imageSemWaitable = true;
            frame.imageAcquired = true;
            frame.fenceWaitable = true;
        }
        else if (err == VK_ERROR_OUT_OF_DATE_KHR) 
        {
            recreateSwapChain();
            return;
        }
        else 
        {
            if (!checkDeviceLost(err))
                LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to acquire next swapchain image: %d", err);
            return;
        }
    }

    ImageResources& image(imageRes[currentImage]);

    if (image.cmdFenceWaitable) 
    {
        devFuncs->vkWaitForFences(dev, 1, &image.cmdFence, VK_TRUE, UINT64_MAX);
        devFuncs->vkResetFences(dev, 1, &image.cmdFence);
        image.cmdFenceWaitable = false;
    }

    if (image.cmdBuf) {
        devFuncs->vkFreeCommandBuffers(dev, cmdPool, 1, &image.cmdBuf);
        image.cmdBuf = 0;
    }

    VkCommandBufferAllocateInfo cmdBufInfo = {
        VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, 
        nullptr, 
        cmdPool, 
        VK_COMMAND_BUFFER_LEVEL_PRIMARY, 
        1 
    };

    VkResult err = devFuncs->vkAllocateCommandBuffers(dev, &cmdBufInfo, &image.cmdBuf);
    if (err != VK_SUCCESS) {
        if (!checkDeviceLost(err))
            LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to allocate frame command buffer: %d", err);
        return;
    }

    VkCommandBufferBeginInfo cmdBufBeginInfo = {
        VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO, 
        nullptr, 
        0, 
        nullptr 
    };
    err = devFuncs->vkBeginCommandBuffer(image.cmdBuf, &cmdBufBeginInfo);
    if (err != VK_SUCCESS) {
        if (!checkDeviceLost(err))
            LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to begin frame command buffer: %d", err);
        return;
    }

    framePending = true;


    // get current timestamp
    //t currentTime = now();
    //deltaTime = currentTime - previousTime;
    //previousTime = currentTime;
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

uint32_t WindowPrivate::chooseTransientImageMemType(VkImage img, uint32_t startIndex)
{
    VkPhysicalDeviceMemoryProperties physDevMemProps;
    vkGetPhysicalDeviceMemoryProperties(physDevs[physDevIndex], &physDevMemProps);
    VkMemoryRequirements memReq;
    devFuncs->vkGetImageMemoryRequirements(dev, img, &memReq);
    uint32_t memTypeIndex = uint32_t(-1);
    if (memReq.memoryTypeBits) {
        // Find a device local + lazily allocated, or at least device local memtype.
        const VkMemoryType* memType = physDevMemProps.memoryTypes;
        bool foundDevLocal = false;
        for (uint32_t i = startIndex; i < physDevMemProps.memoryTypeCount; ++i) {
            if (memReq.memoryTypeBits & (1 << i)) {
                if (memType[i].propertyFlags & VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT) {
                    if (!foundDevLocal) {
                        foundDevLocal = true;
                        memTypeIndex = i;
                    }
                    if (memType[i].propertyFlags & VK_MEMORY_PROPERTY_LAZILY_ALLOCATED_BIT) {
                        memTypeIndex = i;
                        break;
                    }
                }
            }
        }
    }
    return memTypeIndex;
}

///////////////////////////////////////////////////////////////////////////////

bool WindowPrivate::createDefaultRenderPass()
{
    VkAttachmentDescription attDesc[3];
    memset(attDesc, 0, sizeof(attDesc));

    attDesc[0].format = colorFormat;
    attDesc[0].samples = VK_SAMPLE_COUNT_1_BIT;
    attDesc[0].loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR; 
    attDesc[0].storeOp = VK_ATTACHMENT_STORE_OP_STORE;
    attDesc[0].stencilLoadOp = VK_ATTACHMENT_LOAD_OP_DONT_CARE;
    attDesc[0].stencilStoreOp = VK_ATTACHMENT_STORE_OP_DONT_CARE;
    attDesc[0].initialLayout = VK_IMAGE_LAYOUT_UNDEFINED;
    attDesc[0].finalLayout = VK_IMAGE_LAYOUT_PRESENT_SRC_KHR;
    attDesc[1].format = dsFormat;
    attDesc[1].samples = sampleCount;
    attDesc[1].loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR;
    attDesc[1].storeOp = VK_ATTACHMENT_STORE_OP_DONT_CARE;
    attDesc[1].stencilLoadOp = VK_ATTACHMENT_LOAD_OP_CLEAR;
    attDesc[1].stencilStoreOp = VK_ATTACHMENT_STORE_OP_DONT_CARE;
    attDesc[1].initialLayout = VK_IMAGE_LAYOUT_UNDEFINED;
    attDesc[1].finalLayout = VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL;

    VkAttachmentReference colorRef = { 0, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL };
    VkAttachmentReference resolveRef = { 0, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL };
    VkAttachmentReference dsRef = { 1, VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL };
    VkSubpassDescription subPassDesc;
    memset(&subPassDesc, 0, sizeof(subPassDesc));
    subPassDesc.pipelineBindPoint = VK_PIPELINE_BIND_POINT_GRAPHICS;
    subPassDesc.colorAttachmentCount = 1;
    subPassDesc.pColorAttachments = &colorRef;
    subPassDesc.pDepthStencilAttachment = &dsRef;
    VkRenderPassCreateInfo rpInfo;
    memset(&rpInfo, 0, sizeof(rpInfo));
    rpInfo.sType = VK_STRUCTURE_TYPE_RENDER_PASS_CREATE_INFO;
    rpInfo.attachmentCount = 2;
    rpInfo.pAttachments = attDesc;
    rpInfo.subpassCount = 1;
    rpInfo.pSubpasses = &subPassDesc;

    VkResult err = devFuncs->vkCreateRenderPass(dev, &rpInfo, nullptr, &defaultRenderPass);
    if (err != VK_SUCCESS) {
        LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to create renderpass: %d", err);
        return false;
    }
    return true;
}

///////////////////////////////////////////////////////////////////////////////

bool WindowPrivate::createTransientImage(VkFormat format,
    VkImageUsageFlags usage,
    VkImageAspectFlags aspectMask,
    VkImage* images,
    VkDeviceMemory* mem,
    VkImageView* views,
    int count)
{
    VkMemoryRequirements memReq;
    VkResult err;
    for (int i = 0; i < count; ++i) {
        VkImageCreateInfo imgInfo;
        memset(&imgInfo, 0, sizeof(imgInfo));
        imgInfo.sType = VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO;
        imgInfo.imageType = VK_IMAGE_TYPE_2D;
        imgInfo.format = format;
        imgInfo.extent.width = swapChainImageSize.width;
        imgInfo.extent.height = swapChainImageSize.height;
        imgInfo.extent.depth = 1;
        imgInfo.mipLevels = imgInfo.arrayLayers = 1;
        imgInfo.samples = sampleCount;
        imgInfo.tiling = VK_IMAGE_TILING_OPTIMAL;
        imgInfo.usage = usage | VK_IMAGE_USAGE_TRANSIENT_ATTACHMENT_BIT;
        err = devFuncs->vkCreateImage(dev, &imgInfo, nullptr, images + i);
        if (err != VK_SUCCESS) {
            LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to create image: %d", err);
            return false;
        }
        devFuncs->vkGetImageMemoryRequirements(dev, images[i], &memReq);
    }
    VkMemoryAllocateInfo memInfo;
    memset(&memInfo, 0, sizeof(memInfo));
    memInfo.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO;
    memInfo.allocationSize = aligned(memReq.size, memReq.alignment) * count;
    uint32_t startIndex = 0;
    do {
        memInfo.memoryTypeIndex = chooseTransientImageMemType(images[0], startIndex);
        if (memInfo.memoryTypeIndex == uint32_t(-1)) {
            LogWarn(LOG_CAT_VIDEO, "[Window] No suitable memory type found");
            return false;
        }
        startIndex = memInfo.memoryTypeIndex + 1;
        LogDebugFormat(LOG_CAT_VIDEO, "Allocating %u bytes for transient image (memtype %u)",
            uint32_t(memInfo.allocationSize), memInfo.memoryTypeIndex);
        err = devFuncs->vkAllocateMemory(dev, &memInfo, nullptr, mem);
        if (err != VK_SUCCESS && err != VK_ERROR_OUT_OF_DEVICE_MEMORY) {
            LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to allocate image memory: %d", err);
            return false;
        }
    } while (err != VK_SUCCESS);
    VkDeviceSize ofs = 0;
    for (int i = 0; i < count; ++i) {
        err = devFuncs->vkBindImageMemory(dev, images[i], *mem, ofs);
        if (err != VK_SUCCESS) {
            LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to bind image memory: %d", err);
            return false;
        }
        ofs += aligned(memReq.size, memReq.alignment);
        VkImageViewCreateInfo imgViewInfo;
        memset(&imgViewInfo, 0, sizeof(imgViewInfo));
        imgViewInfo.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO;
        imgViewInfo.image = images[i];
        imgViewInfo.viewType = VK_IMAGE_VIEW_TYPE_2D;
        imgViewInfo.format = format;
        imgViewInfo.components.r = VK_COMPONENT_SWIZZLE_R;
        imgViewInfo.components.g = VK_COMPONENT_SWIZZLE_G;
        imgViewInfo.components.b = VK_COMPONENT_SWIZZLE_B;
        imgViewInfo.components.a = VK_COMPONENT_SWIZZLE_A;
        imgViewInfo.subresourceRange.aspectMask = aspectMask;
        imgViewInfo.subresourceRange.levelCount = imgViewInfo.subresourceRange.layerCount = 1;
        err = devFuncs->vkCreateImageView(dev, &imgViewInfo, nullptr, views + i);
        if (err != VK_SUCCESS) {
            LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to create image view: %d", err);
            return false;
        }
    }
    return true;
}

///////////////////////////////////////////////////////////////////////////////

void WindowPrivate::destroy() noexcept
{ 
    releaseSwapChain();
    reset();

    SDL_DestroyWindow(sdlWindow);
}

///////////////////////////////////////////////////////////////////////////////

void WindowPrivate::endFrame()
{
    if (!dev || !swapChain)
        return;

    FrameResources& frame(frameRes[currentFrame]);
    ImageResources& image(imageRes[currentImage]);

    // Finish the main command buffer
    VkResult err = devFuncs->vkEndCommandBuffer(image.cmdBuf);
    if (err != VK_SUCCESS) {
        if (!checkDeviceLost(err))
            LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to end frame command buffer: %d", err);
        return;
    }

    if (gfxQueueFamilyIdx != presQueueFamilyIdx)
    {
        //todo(jbltx) create CmdPipelineBarrier to transit image between 2 different queues 
    }

    // prepare command buffer submission
    VkSubmitInfo submitInfo{};
    submitInfo.sType = VK_STRUCTURE_TYPE_SUBMIT_INFO;

    VkPipelineStageFlags waitStages[] = { VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT };
    submitInfo.waitSemaphoreCount = 1;
    submitInfo.pWaitSemaphores = &frame.imageSem;
    submitInfo.pWaitDstStageMask = waitStages;
    submitInfo.commandBufferCount = 1;
    submitInfo.pCommandBuffers = &image.cmdBuf;
    submitInfo.signalSemaphoreCount = 1;
    submitInfo.pSignalSemaphores = &frame.drawSem;

    // force reset the fence since its not reinitialized automatically
    devFuncs->vkResetFences(dev, 1, &image.cmdFence);
    // submit the command buffer for this image
    err = devFuncs->vkQueueSubmit(gfxQueue, 1, &submitInfo, image.cmdFence);
    if (err != VK_SUCCESS)
    {
        if (!checkDeviceLost(err))
        {
            LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to submit command buffer to graphics queue: %d", err);
            return;
        }
        return;
    }
    else
    {
        frame.imageSemWaitable = false;
        image.cmdFenceWaitable = true;
    }

    if (gfxQueueFamilyIdx != presQueueFamilyIdx)
    {
        //todo(jbltx) support presentation in other queue (submit to queue)
    }

    // prepare presentation submission
    VkPresentInfoKHR presentInfo{};
    presentInfo.sType = VK_STRUCTURE_TYPE_PRESENT_INFO_KHR;
    presentInfo.waitSemaphoreCount = 1;
    presentInfo.pWaitSemaphores = gfxQueueFamilyIdx == presQueueFamilyIdx ? &frame.drawSem : &frame.presTransSem;
    presentInfo.swapchainCount = 1;
    presentInfo.pSwapchains = &swapChain;
    presentInfo.pImageIndices = &currentImage;

    err = devFuncs->vkQueuePresentKHR(presQueue, &presentInfo);
    if (err != VK_SUCCESS) {
        if (err == VK_ERROR_OUT_OF_DATE_KHR || err == VK_SUBOPTIMAL_KHR) {
            recreateSwapChain();
            return;
        }
        else
        {
            if (!checkDeviceLost(err))
            {
                LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to present: %d", err);
                return;
            }
        }
    }

    frame.imageAcquired = false;
    
    // inst->presentQueued(q);

    currentFrame = (currentFrame + 1) % frameLag;
}

///////////////////////////////////////////////////////////////////////////////

void WindowPrivate::frameReady()
{
    assert(std::this_thread::get_id() == MAIN_THREAD_ID);
    
    if (!framePending) {
        LogWarn(LOG_CAT_VIDEO, "[Window] frameReady() called without pending frame");
        return;
    }
    framePending = false;
    endFrame();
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

    LogInfo(LOG_CAT_VIDEO, "[Window] Window initialization");

    inst = kApp->inst();

    if (!inst)
    {
        LogWarn(LOG_CAT_VIDEO, "[Window] Attempted to initialize Window without a VulkanInstance");
        status = StatusFailRetry;
        return;
    }

    if (!surface)
    {
        surface = VulkanInstance::surfaceForWindow(q);
        if (surface == VK_NULL_HANDLE)
        {
            LogError(LOG_CAT_VIDEO, "[Window] Failed to retrieve Vulkan surface for window");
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


    VkCommandPoolCreateInfo poolInfo;
    memset(&poolInfo, 0, sizeof(poolInfo));
    poolInfo.sType = VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO;
    poolInfo.queueFamilyIndex = gfxQueueFamilyIdx;
    err = devFuncs->vkCreateCommandPool(dev, &poolInfo, nullptr, &cmdPool);
    if (err != VK_SUCCESS) {
        LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to create command pool: %d", err);
        status = StatusFail;
        return;
    }
    if (gfxQueueFamilyIdx != presQueueFamilyIdx) {
        poolInfo.queueFamilyIndex = presQueueFamilyIdx;
        err = devFuncs->vkCreateCommandPool(dev, &poolInfo, nullptr, &presCmdPool);
        if (err != VK_SUCCESS) {
            LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to create command pool for present queue: %d", err);
            status = StatusFail;
            return;
        }
    }

    VkPhysicalDeviceMemoryProperties physDevMemProps;
    vkGetPhysicalDeviceMemoryProperties(physDev, &physDevMemProps);
    for (uint32_t i = 0; i < physDevMemProps.memoryTypeCount; ++i)
    {
        const VkMemoryType* memType = physDevMemProps.memoryTypes;
        LogDebugFormat(LOG_CAT_VIDEO, "memoryTypes %d: flags=0x%x", i, memType[i].propertyFlags);
        const int hostVisibleAndCoherent = VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT;
        if ((memType[i].propertyFlags & hostVisibleAndCoherent) == hostVisibleAndCoherent)
        {
            if (memType[i].propertyFlags & VK_MEMORY_PROPERTY_HOST_CACHED_BIT)
            {
                LogDebugFormat(LOG_CAT_VIDEO, "hostVisibleMemIndex = %d", i);
                break;
            }
        }
    }

    for (uint32_t i = 0; i < physDevMemProps.memoryTypeCount; ++i) 
    {
        const VkMemoryType* memType = physDevMemProps.memoryTypes;
        // Just pick the first device local memtype.
        if (memType[i].propertyFlags & VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT) 
        {
            LogDebugFormat(LOG_CAT_VIDEO, "deviceLocalMemIndex = %d", i);
            break;
        }
    }

    if (!vkGetPhysicalDeviceSurfaceCapabilitiesKHR || !vkGetPhysicalDeviceSurfaceFormatsKHR) 
    {
        LogWarn(LOG_CAT_VIDEO, "[Window] Physical device surface queries not available");
        status = StatusFail;
        return;
    }

    uint32_t formatCount = 0;
    vkGetPhysicalDeviceSurfaceFormatsKHR(physDev, surface, &formatCount, nullptr);
    std::vector<VkSurfaceFormatKHR> formats(formatCount);
    if (formatCount)
        vkGetPhysicalDeviceSurfaceFormatsKHR(physDev, surface, &formatCount, formats.data());

    colorFormat = VK_FORMAT_B8G8R8A8_UNORM;
    colorSpace = VkColorSpaceKHR(0);

    if (!formats.empty() && formats[0].format != VK_FORMAT_UNDEFINED) 
    {
        colorFormat = formats[0].format;
        colorSpace = formats[0].colorSpace;
    }

    const VkFormat dsFormatCandidates[] = 
    {
        VK_FORMAT_D24_UNORM_S8_UINT,
        VK_FORMAT_D32_SFLOAT_S8_UINT,
        VK_FORMAT_D16_UNORM_S8_UINT
    };

    const int dsFormatCandidateCount = sizeof(dsFormatCandidates) / sizeof(VkFormat);
    int dsFormatIdx = 0;
    while (dsFormatIdx < dsFormatCandidateCount) 
    {
        dsFormat = dsFormatCandidates[dsFormatIdx];
        VkFormatProperties fmtProp;
        vkGetPhysicalDeviceFormatProperties(physDev, dsFormat, &fmtProp);
        if (fmtProp.optimalTilingFeatures & VK_FORMAT_FEATURE_DEPTH_STENCIL_ATTACHMENT_BIT)
            break;
        ++dsFormatIdx;
    }
    if (dsFormatIdx == dsFormatCandidateCount)
        LogWarn(LOG_CAT_VIDEO, "[Window] Unable to find an optimal depth-stencil format");

    LogDebugFormat(LOG_CAT_VIDEO, "Color format: %d Depth-stencil format: %d", colorFormat, dsFormat);

    if (!createDefaultRenderPass())
        return;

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
    assert(status >= StatusDeviceReady);

    swapChainImageSize = q->drawableSize() /*q->size() * q->devicePixelRatio()*/;

    if (swapChainImageSize.isEmpty())
        return;

    devFuncs->vkDeviceWaitIdle(dev);

    VkPhysicalDevice physDev = physDevs.at(physDevIndex);
    VkSurfaceCapabilitiesKHR surfaceCaps;
    vkGetPhysicalDeviceSurfaceCapabilitiesKHR(physDev, surface, &surfaceCaps);
    uint32_t reqBufferCount = swapChainBufferCount;
    if (surfaceCaps.maxImageCount)
        reqBufferCount = std::max(surfaceCaps.minImageCount, std::min(reqBufferCount, surfaceCaps.maxImageCount));

    VkExtent2D bufferSize = surfaceCaps.currentExtent;
    if (bufferSize.width == uint32_t(-1)) {
        assert(bufferSize.height == uint32_t(-1));
        bufferSize.width = swapChainImageSize.width;
        bufferSize.height = swapChainImageSize.height;
    }
    else {
        swapChainImageSize = Extent2D(bufferSize.width, bufferSize.height);
    }

    VkSurfaceTransformFlagBitsKHR preTransform =
        (surfaceCaps.supportedTransforms & VK_SURFACE_TRANSFORM_IDENTITY_BIT_KHR)
        ? VK_SURFACE_TRANSFORM_IDENTITY_BIT_KHR
        : surfaceCaps.currentTransform;

    VkCompositeAlphaFlagBitsKHR compositeAlpha =
        (surfaceCaps.supportedCompositeAlpha & VK_COMPOSITE_ALPHA_INHERIT_BIT_KHR)
        ? VK_COMPOSITE_ALPHA_INHERIT_BIT_KHR
        : VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR;
    
    VkImageUsageFlags usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT;
    swapChainSupportsReadBack = (surfaceCaps.supportedUsageFlags & VK_IMAGE_USAGE_TRANSFER_SRC_BIT);
    if (swapChainSupportsReadBack)
        usage |= VK_IMAGE_USAGE_TRANSFER_SRC_BIT;

    VkSwapchainKHR oldSwapChain = swapChain;
    VkSwapchainCreateInfoKHR swapChainInfo;
    memset(&swapChainInfo, 0, sizeof(swapChainInfo));
    swapChainInfo.sType = VK_STRUCTURE_TYPE_SWAPCHAIN_CREATE_INFO_KHR;
    swapChainInfo.surface = surface;
    swapChainInfo.minImageCount = reqBufferCount;
    swapChainInfo.imageFormat = colorFormat;
    swapChainInfo.imageColorSpace = colorSpace;
    swapChainInfo.imageExtent = bufferSize;
    swapChainInfo.imageArrayLayers = 1;
    swapChainInfo.imageUsage = usage;
    swapChainInfo.imageSharingMode = VK_SHARING_MODE_EXCLUSIVE;
    swapChainInfo.preTransform = preTransform;
    swapChainInfo.compositeAlpha = compositeAlpha;
    swapChainInfo.presentMode = presentMode;
    swapChainInfo.clipped = true;
    swapChainInfo.oldSwapchain = oldSwapChain;

    LogDebugFormat(LOG_CAT_VIDEO, 
        "Creating new swap chain of %d buffers, size %dx%d", 
        reqBufferCount, bufferSize.width, bufferSize.height);

    VkSwapchainKHR newSwapChain = VK_NULL_HANDLE;
    VkResult err = vkCreateSwapchainKHR(dev, &swapChainInfo, nullptr, &newSwapChain);
    if (err != VK_SUCCESS) {
        LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to create swap chain: %d", err);
        return;
    }

    if (oldSwapChain)
        releaseSwapChain();

    swapChain = newSwapChain;

    uint32_t actualSwapChainBufferCount = 0;
    err = vkGetSwapchainImagesKHR(dev, swapChain, &actualSwapChainBufferCount, nullptr);
    if (err != VK_SUCCESS || actualSwapChainBufferCount < 2) {
        LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to get swapchain images: %d (count=%d)", err, actualSwapChainBufferCount);
        return;
    }
    LogDebugFormat(LOG_CAT_VIDEO, "Actual swap chain buffer count: %d (supportsReadback=%d)",
        actualSwapChainBufferCount, swapChainSupportsReadBack);
    if (actualSwapChainBufferCount > MAX_SWAPCHAIN_BUFFER_COUNT) {
        LogWarnFormat(LOG_CAT_VIDEO, "[Window] Too many swapchain buffers (%d)", actualSwapChainBufferCount);
        return;
    }
    swapChainBufferCount = actualSwapChainBufferCount;
    VkImage swapChainImages[MAX_SWAPCHAIN_BUFFER_COUNT];
    err = vkGetSwapchainImagesKHR(dev, swapChain, &actualSwapChainBufferCount, swapChainImages);
    if (err != VK_SUCCESS) {
        LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to get swapchain images: %d", err);
        return;
    }

    if (!createTransientImage(dsFormat,
        VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT,
        VK_IMAGE_ASPECT_DEPTH_BIT | VK_IMAGE_ASPECT_STENCIL_BIT,
        &dsImage,
        &dsMem,
        &dsView,
        1))
    {
        return;
    }

    VkFenceCreateInfo fenceInfo = { VK_STRUCTURE_TYPE_FENCE_CREATE_INFO, nullptr, VK_FENCE_CREATE_SIGNALED_BIT };

    for (int i = 0; i < swapChainBufferCount; ++i)
    {
        ImageResources& image(imageRes[i]);
        image.image = swapChainImages[i];

        VkImageViewCreateInfo imgViewInfo;
        memset(&imgViewInfo, 0, sizeof(imgViewInfo));
        imgViewInfo.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO;
        imgViewInfo.image = swapChainImages[i];
        imgViewInfo.viewType = VK_IMAGE_VIEW_TYPE_2D;
        imgViewInfo.format = colorFormat;
        imgViewInfo.components.r = VK_COMPONENT_SWIZZLE_R;
        imgViewInfo.components.g = VK_COMPONENT_SWIZZLE_G;
        imgViewInfo.components.b = VK_COMPONENT_SWIZZLE_B;
        imgViewInfo.components.a = VK_COMPONENT_SWIZZLE_A;
        imgViewInfo.subresourceRange.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
        imgViewInfo.subresourceRange.levelCount = imgViewInfo.subresourceRange.layerCount = 1;
        err = devFuncs->vkCreateImageView(dev, &imgViewInfo, nullptr, &image.imageView);

        if (err != VK_SUCCESS) {
            LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to create swapchain image view %d: %d", i, err);
            return;
        }
        err = devFuncs->vkCreateFence(dev, &fenceInfo, nullptr, &image.cmdFence);
        if (err != VK_SUCCESS) {
            LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to create command buffer fence: %d", err);
            return;
        }
        image.cmdFenceWaitable = true; // fence was created in signaled state
        VkImageView views[2] = { image.imageView, dsView };
        VkFramebufferCreateInfo fbInfo;
        memset(&fbInfo, 0, sizeof(fbInfo));
        fbInfo.sType = VK_STRUCTURE_TYPE_FRAMEBUFFER_CREATE_INFO;
        fbInfo.renderPass = defaultRenderPass;
        fbInfo.attachmentCount = 2;
        fbInfo.pAttachments = views;
        fbInfo.width = swapChainImageSize.width;
        fbInfo.height = swapChainImageSize.height;
        fbInfo.layers = 1;
        VkResult err = devFuncs->vkCreateFramebuffer(dev, &fbInfo, nullptr, &image.fb);
        if (err != VK_SUCCESS) {
            LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to create framebuffer: %d", err);
            return;
        }

        if (gfxQueueFamilyIdx != presQueueFamilyIdx)
        {
            //todo(jbltx) Create other command buffer and image memory barrier for other queue
        }
    }

    currentImage = 0;

    VkSemaphoreCreateInfo semInfo = { VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO, nullptr, 0 };

    for (int i = 0; i < frameLag; ++i)
    {
        FrameResources& frame(frameRes[i]);
        frame.imageAcquired = false;
        frame.imageSemWaitable = false;
        devFuncs->vkCreateFence(dev, &fenceInfo, nullptr, &frame.fence);
        frame.fenceWaitable = true; // fence was created in signaled state
        devFuncs->vkCreateSemaphore(dev, &semInfo, nullptr, &frame.imageSem);
        devFuncs->vkCreateSemaphore(dev, &semInfo, nullptr, &frame.drawSem);
        if (gfxQueueFamilyIdx != presQueueFamilyIdx)
            devFuncs->vkCreateSemaphore(dev, &semInfo, nullptr, &frame.presTransSem);
    }

    currentFrame = 0;

    /*if (renderer)
        renderer->initSwapChainResources();*/

    status = StatusReady;
}

///////////////////////////////////////////////////////////////////////////////


void WindowPrivate::releaseSwapChain() noexcept
{
    if (!dev || !swapChain) // do not rely on 'status', a half done init must be cleaned properly too
        return;
    LogDebug(LOG_CAT_VIDEO, "Releasing swapchain");
    devFuncs->vkDeviceWaitIdle(dev);
    /*if (renderer) {
        renderer->releaseSwapChainResources();
        devFuncs->vkDeviceWaitIdle(dev);
    }*/
    for (int i = 0; i < frameLag; ++i) {
        FrameResources& frame(frameRes[i]);
        if (frame.fence) {
            if (frame.fenceWaitable)
                devFuncs->vkWaitForFences(dev, 1, &frame.fence, VK_TRUE, UINT64_MAX);
            devFuncs->vkDestroyFence(dev, frame.fence, nullptr);
            frame.fence = VK_NULL_HANDLE;
            frame.fenceWaitable = false;
        }
        if (frame.imageSem) {
            devFuncs->vkDestroySemaphore(dev, frame.imageSem, nullptr);
            frame.imageSem = VK_NULL_HANDLE;
        }
        if (frame.drawSem) {
            devFuncs->vkDestroySemaphore(dev, frame.drawSem, nullptr);
            frame.drawSem = VK_NULL_HANDLE;
        }
        if (frame.presTransSem) {
            devFuncs->vkDestroySemaphore(dev, frame.presTransSem, nullptr);
            frame.presTransSem = VK_NULL_HANDLE;
        }
    }
    for (int i = 0; i < swapChainBufferCount; ++i) {
        ImageResources& image(imageRes[i]);
        if (image.cmdFence) {
            if (image.cmdFenceWaitable)
                devFuncs->vkWaitForFences(dev, 1, &image.cmdFence, VK_TRUE, UINT64_MAX);
            devFuncs->vkDestroyFence(dev, image.cmdFence, nullptr);
            image.cmdFence = VK_NULL_HANDLE;
            image.cmdFenceWaitable = false;
        }
        if (image.fb) {
            devFuncs->vkDestroyFramebuffer(dev, image.fb, nullptr);
            image.fb = VK_NULL_HANDLE;
        }
        if (image.imageView) {
            devFuncs->vkDestroyImageView(dev, image.imageView, nullptr);
            image.imageView = VK_NULL_HANDLE;
        }
        if (image.cmdBuf) {
            devFuncs->vkFreeCommandBuffers(dev, cmdPool, 1, &image.cmdBuf);
            image.cmdBuf = VK_NULL_HANDLE;
        }
        if (image.presTransCmdBuf) {
            devFuncs->vkFreeCommandBuffers(dev, presCmdPool, 1, &image.presTransCmdBuf);
            image.presTransCmdBuf = VK_NULL_HANDLE;
        }
        if (image.msaaImageView) {
            devFuncs->vkDestroyImageView(dev, image.msaaImageView, nullptr);
            image.msaaImageView = VK_NULL_HANDLE;
        }
        if (image.msaaImage) {
            devFuncs->vkDestroyImage(dev, image.msaaImage, nullptr);
            image.msaaImage = VK_NULL_HANDLE;
        }
    }
    if (msaaImageMem) {
        devFuncs->vkFreeMemory(dev, msaaImageMem, nullptr);
        msaaImageMem = VK_NULL_HANDLE;
    }
    if (dsView) {
        devFuncs->vkDestroyImageView(dev, dsView, nullptr);
        dsView = VK_NULL_HANDLE;
    }
    if (dsImage) {
        devFuncs->vkDestroyImage(dev, dsImage, nullptr);
        dsImage = VK_NULL_HANDLE;
    }
    if (dsMem) {
        devFuncs->vkFreeMemory(dev, dsMem, nullptr);
        dsMem = VK_NULL_HANDLE;
    }
    if (swapChain) {
        vkDestroySwapchainKHR(dev, swapChain, nullptr);
        swapChain = VK_NULL_HANDLE;
    }
    if (status == StatusReady)
        status = StatusDeviceReady;
}

///////////////////////////////////////////////////////////////////////////////

void WindowPrivate::renderPipeline(IRenderPipeline* renderPipeline)
{
    ImageResources& image(imageRes[currentImage]);
    
    VkClearColorValue clearColor = { { 0.0f, 0.0f, 0.0f, 1.0f } };
    VkClearDepthStencilValue clearDS = { 1.0f, 0 };
    VkClearValue clearValues[3];
    memset(clearValues, 0, sizeof(clearValues));
    clearValues[0].color = clearValues[2].color = clearColor;
    clearValues[1].depthStencil = clearDS;
    
    VkRenderPassBeginInfo rpBeginInfo;
    memset(&rpBeginInfo, 0, sizeof(rpBeginInfo));
    rpBeginInfo.sType = VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO;
    rpBeginInfo.renderPass = defaultRenderPass;
    rpBeginInfo.framebuffer = image.fb;
    rpBeginInfo.renderArea.extent.width = swapChainImageSize.width;
    rpBeginInfo.renderArea.extent.height = swapChainImageSize.height;
    rpBeginInfo.clearValueCount = sampleCount > VK_SAMPLE_COUNT_1_BIT ? 3 : 2;
    rpBeginInfo.pClearValues = clearValues;
    devFuncs->vkCmdBeginRenderPass(image.cmdBuf, &rpBeginInfo, VK_SUBPASS_CONTENTS_INLINE);
    
    RenderingContext context{};
    std::vector<Camera*> cams;
    renderPipeline->render(context, cams);
    
    devFuncs->vkCmdEndRenderPass(image.cmdBuf);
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

    if (defaultRenderPass) 
    {
        devFuncs->vkDestroyRenderPass(dev, defaultRenderPass, nullptr);
        defaultRenderPass = VK_NULL_HANDLE;
    }

    if (cmdPool) 
    {
        devFuncs->vkDestroyCommandPool(dev, cmdPool, nullptr);
        cmdPool = VK_NULL_HANDLE;
    }

    if (presCmdPool) 
    {
        devFuncs->vkDestroyCommandPool(dev, presCmdPool, nullptr);
        presCmdPool = VK_NULL_HANDLE;
    }

    if (dev) 
    {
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

#if 0
#define PI 3.14159265359

static VkBuffer g_hVertexBuffer = VK_NULL_HANDLE;
static VkPipelineLayout g_hPipelineLayout = VK_NULL_HANDLE;
static VkDescriptorSet g_hDescriptorSet = VK_NULL_HANDLE;
static VkBuffer g_hIndexBuffer = VK_NULL_HANDLE;
static uint32_t g_IndexCount = 0;
static VkPipeline g_hPipeline = VK_NULL_HANDLE;
static uint32_t g_tick = 0;

struct vec3
{
    vec3(float x, float y, float z);
    
    float m_x;
    float m_y;
    float m_z;
};

struct mat4
{
    mat4 operator*(const mat4 &other);
    static mat4 LookAt(vec3 p1, vec3 p2, vec3 p3);
    static mat4 Perspective(float p1, float p2, float p3, float p4);
    static mat4 RotationY(float angle);

    float m_11;
    float m_12;
    float m_13;
    float m_14;
    
    float m_21;
    float m_22;
    float m_23;
    float m_24;
    
    float m_31;
    float m_32;
    float m_33;
    float m_34;
    
    float m_41;
    float m_42;
    float m_43;
    float m_44;
};

struct UniformBufferObject
{
    mat4 ModelViewProj;
};

static void createMesh()
{
    
}

void WindowPrivate::update()
{
    //todo(jbltx) fill the command buffer here

    ImageResources& image(imageRes[currentImage]);

    VkClearColorValue clearColor = { { 0.0f, 0.0f, 0.0f, 1.0f } };
    VkClearDepthStencilValue clearDS = { 1.0f, 0 };
    VkClearValue clearValues[3];
    memset(clearValues, 0, sizeof(clearValues));
    clearValues[0].color = clearValues[2].color = clearColor;
    clearValues[1].depthStencil = clearDS;
    
    VkRenderPassBeginInfo rpBeginInfo;
    memset(&rpBeginInfo, 0, sizeof(rpBeginInfo));
    rpBeginInfo.sType = VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO;
    rpBeginInfo.renderPass = defaultRenderPass;
    rpBeginInfo.framebuffer = image.fb;
    rpBeginInfo.renderArea.extent.width = swapChainImageSize.width;
    rpBeginInfo.renderArea.extent.height = swapChainImageSize.height;
    rpBeginInfo.clearValueCount = sampleCount > VK_SAMPLE_COUNT_1_BIT ? 3 : 2;
    rpBeginInfo.pClearValues = clearValues;
    devFuncs->vkCmdBeginRenderPass(image.cmdBuf, &rpBeginInfo, VK_SUBPASS_CONTENTS_INLINE);
    
    devFuncs->vkCmdBindPipeline(
      image.cmdBuf,
      VK_PIPELINE_BIND_POINT_GRAPHICS,
      g_hPipeline);
    
    mat4 view = mat4::LookAt(
     vec3(0.f, 0.f, 0.f),
     vec3(0.f, -2.f, 4.f),
     vec3(0.f, 1.f, 0.f));
    mat4 proj = mat4::Perspective(
      1.0471975511966f, // 60 degrees
      (float)swapChainImageSize.width / (float)swapChainImageSize.height,
      0.1f,
      1000.f);
    mat4 viewProj = view * proj;
    
    devFuncs->vkCmdBindDescriptorSets(
        image.cmdBuf,
        VK_PIPELINE_BIND_POINT_GRAPHICS,
        g_hPipelineLayout,
        0,
        1,
        &g_hDescriptorSet,
        0,
        nullptr);
    
    float rotationAngle = (float)(g_tick++) * 0.001f * (float)PI * 0.2f;
    mat4 model = mat4::RotationY(rotationAngle);
    
    UniformBufferObject ubo = {};
    ubo.ModelViewProj = model * viewProj;
    devFuncs->vkCmdPushConstants(image.cmdBuf, g_hPipelineLayout, VK_SHADER_STAGE_VERTEX_BIT, 0, sizeof(UniformBufferObject), &ubo);
    
    VkBuffer vertexBuffers[] = { g_hVertexBuffer };
    VkDeviceSize offsets[] = { 0 };
    devFuncs->vkCmdBindVertexBuffers(image.cmdBuf, 0, 1, vertexBuffers, offsets);
    
    devFuncs->vkCmdBindIndexBuffer(image.cmdBuf, g_hIndexBuffer, 0, VK_INDEX_TYPE_UINT16);
    
    devFuncs->vkCmdDrawIndexed(image.cmdBuf, g_IndexCount, 1, 0, 0, 0);
    
    devFuncs->vkCmdEndRenderPass(image.cmdBuf);
}


#endif // 0
