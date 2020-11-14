#include "WindowPrivate.h"

#include <KeplerEngine/Graphics/Window.h>
#include <KeplerEngine/Core/Application.h>
#include <KeplerEngine/Core/Logger.h>
#include <KeplerEngine/Graphics/IRenderPipeline.h>
#include "RenderingContextPrivate.h"
#include "../../../thirdParty/SDL/src/video/khronos/vulkan/vulkan.h"
#include <SDL2/SDL.h>
#include <SDL2/SDL_vulkan.h>

#include <cassert>
#include <string>
#include <thread>

using namespace KeplerEngine;

///////////////////////////////////////////////////////////////////////////////

static const std::thread::id MAIN_THREAD_ID = std::this_thread::get_id();

///////////////////////////////////////////////////////////////////////////////

static VmaVulkanFunctions toVmaVulkanFunctions(VolkDeviceTable* pVulkanFunctions)
{
    VmaVulkanFunctions ret = {};
#define COPY_INSTANCE_FUNC(funcName) \
    if(funcName) ret.funcName = funcName;

#define COPY_DEVICE_FUNC(funcName) \
    if(pVulkanFunctions->funcName != nullptr) ret.funcName = pVulkanFunctions->funcName;

    COPY_INSTANCE_FUNC(vkGetPhysicalDeviceProperties);
    COPY_INSTANCE_FUNC(vkGetPhysicalDeviceMemoryProperties);
    COPY_DEVICE_FUNC(vkAllocateMemory);
    COPY_DEVICE_FUNC(vkFreeMemory);
    COPY_DEVICE_FUNC(vkMapMemory);
    COPY_DEVICE_FUNC(vkUnmapMemory);
    COPY_DEVICE_FUNC(vkFlushMappedMemoryRanges);
    COPY_DEVICE_FUNC(vkInvalidateMappedMemoryRanges);
    COPY_DEVICE_FUNC(vkBindBufferMemory);
    COPY_DEVICE_FUNC(vkBindImageMemory);
    COPY_DEVICE_FUNC(vkGetBufferMemoryRequirements);
    COPY_DEVICE_FUNC(vkGetImageMemoryRequirements);
    COPY_DEVICE_FUNC(vkCreateBuffer);
    COPY_DEVICE_FUNC(vkDestroyBuffer);
    COPY_DEVICE_FUNC(vkCreateImage);
    COPY_DEVICE_FUNC(vkDestroyImage);
    COPY_DEVICE_FUNC(vkCmdCopyBuffer);
#if VMA_DEDICATED_ALLOCATION || VMA_VULKAN_VERSION >= 1001000
    COPY_DEVICE_FUNC(vkGetBufferMemoryRequirements2KHR);
    COPY_DEVICE_FUNC(vkGetImageMemoryRequirements2KHR);
#endif
#if VMA_BIND_MEMORY2 || VMA_VULKAN_VERSION >= 1001000
    COPY_DEVICE_FUNC(vkBindBufferMemory2KHR);
    COPY_DEVICE_FUNC(vkBindImageMemory2KHR);
#endif
#if VMA_MEMORY_BUDGET
    COPY_INSTANCE_FUNC(vkGetPhysicalDeviceMemoryProperties2KHR);
#endif

#undef COPY_DEVICE_FUNC
#undef COPY_INSTANCE_FUNC

    return ret;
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

std::vector<VkPhysicalDeviceProperties> WindowPrivate::availablePhysicalDevices()
{
    if (!m_context.m_physicalDevices.empty() && !physDevProps.empty())
        return physDevProps;
    if (!inst) {
        LogWarn(LOG_CAT_VIDEO, "[Window] Attempted to call availablePhysicalDevices() without a QVulkanInstance");
        return physDevProps;
    }
    uint32_t count = 1;
    VkResult err = vkEnumeratePhysicalDevices(inst->vkInstance(), &count, nullptr);
    if (err != VK_SUCCESS) {
        LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to get physical device count: %d", err);
        return physDevProps;
    }
    LogDebugFormat(LOG_CAT_VIDEO, "%d physical device(s)", count);
    if (!count)
        return physDevProps;
    std::vector<VkPhysicalDevice> devs(count);
    err = vkEnumeratePhysicalDevices(inst->vkInstance(), &count, devs.data());
    if (err != VK_SUCCESS) {
        LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to enumerate physical devices: %d", err);
        return physDevProps;
    }
    m_context.m_physicalDevices = devs;
    physDevProps.resize(count);
    for (uint32_t i = 0; i < count; ++i) {
        VkPhysicalDeviceProperties* p = &physDevProps[i];
        vkGetPhysicalDeviceProperties(m_context.m_physicalDevices.at(i), p);
        LogDebugFormat(LOG_CAT_VIDEO, "Physical device [%d]: name '%s' version %d.%d.%d", i, p->deviceName,
            VK_VERSION_MAJOR(p->driverVersion), VK_VERSION_MINOR(p->driverVersion),
            VK_VERSION_PATCH(p->driverVersion));
    }
    return physDevProps;
}

///////////////////////////////////////////////////////////////////////////////

void WindowPrivate::beginFrame()
{
    ensureStarted();

    if (status != StatusReady)
        return;

    if (!m_context.m_pDevice || !swapChain || framePending)
        return;

    if (q->drawableSize().width() != m_context.m_swapChainImageSize.width ||
        q->drawableSize().height() != m_context.m_swapChainImageSize.height) 
    {
        recreateSwapChain();
        if (!swapChain)
            return;
    }

    FrameResources& frame(frameRes[currentFrame]);

    if (!frame.imageAcquired)
    {
        if (frame.fenceWaitable) 
        {
            m_context.m_pDevFuncs->vkWaitForFences(m_context.m_pDevice, 1, &frame.fence, VK_TRUE, UINT64_MAX);
            m_context.m_pDevFuncs->vkResetFences(m_context.m_pDevice, 1, &frame.fence);
            frame.fenceWaitable = false;
        }

        VkResult err = vkAcquireNextImageKHR(m_context.m_pDevice, swapChain, UINT64_MAX,
            frame.imageSem, frame.fence, &m_context.m_currentImage);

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

    ImageResource& image(m_context.m_imageRes[m_context.m_currentImage]);

    if (image.cmdFenceWaitable) 
    {
        m_context.m_pDevFuncs->vkWaitForFences(m_context.m_pDevice, 1, &image.cmdFence, VK_TRUE, UINT64_MAX);
        m_context.m_pDevFuncs->vkResetFences(m_context.m_pDevice, 1, &image.cmdFence);
        image.cmdFenceWaitable = false;
    }

    if (image.cmdBuf) {
        m_context.m_pDevFuncs->vkFreeCommandBuffers(m_context.m_pDevice, cmdPool, 1, &image.cmdBuf);
        image.cmdBuf = 0;
    }

    VkCommandBufferAllocateInfo cmdBufInfo = {
        VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, 
        nullptr, 
        cmdPool, 
        VK_COMMAND_BUFFER_LEVEL_PRIMARY, 
        1 
    };

    VkResult err = m_context.m_pDevFuncs->vkAllocateCommandBuffers(m_context.m_pDevice, &cmdBufInfo, &image.cmdBuf);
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
    err = m_context.m_pDevFuncs->vkBeginCommandBuffer(image.cmdBuf, &cmdBufBeginInfo);
    if (err != VK_SUCCESS) {
        if (!checkDeviceLost(err))
            LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to begin frame command buffer: %d", err);
        return;
    }

    framePending = true;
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

bool WindowPrivate::createDefaultRenderPass()
{
    VkAttachmentDescription attDesc[3];
    memset(attDesc, 0, sizeof(attDesc));

    attDesc[0].format = m_context.m_surfaceFormat.format;
    attDesc[0].samples = VK_SAMPLE_COUNT_1_BIT;
    attDesc[0].loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR; 
    attDesc[0].storeOp = VK_ATTACHMENT_STORE_OP_STORE;
    attDesc[0].stencilLoadOp = VK_ATTACHMENT_LOAD_OP_DONT_CARE;
    attDesc[0].stencilStoreOp = VK_ATTACHMENT_STORE_OP_DONT_CARE;
    attDesc[0].initialLayout = VK_IMAGE_LAYOUT_UNDEFINED;
    attDesc[0].finalLayout = VK_IMAGE_LAYOUT_PRESENT_SRC_KHR;
    attDesc[1].format = m_context.m_depthFormat;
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

    VkResult err = m_context.m_pDevFuncs->vkCreateRenderPass(m_context.m_pDevice, &rpInfo, nullptr, &m_context.m_pMainRenderPass);
    if (err != VK_SUCCESS) {
        LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to create renderpass: %d", err);
        return false;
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
    if (!m_context.m_pDevice || !swapChain)
        return;

    FrameResources& frame(frameRes[currentFrame]);
    ImageResource& image(m_context.m_imageRes[m_context.m_currentImage]);

    // Finish the main command buffer
    VkResult err = m_context.m_pDevFuncs->vkEndCommandBuffer(image.cmdBuf);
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
    m_context.m_pDevFuncs->vkResetFences(m_context.m_pDevice, 1, &image.cmdFence);
    // submit the command buffer for this image
    err = m_context.m_pDevFuncs->vkQueueSubmit(m_context.m_pGfxQueue, 1, &submitInfo, image.cmdFence);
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
    presentInfo.pImageIndices = &m_context.m_currentImage;

    err = m_context.m_pDevFuncs->vkQueuePresentKHR(presQueue, &presentInfo);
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

VkFormat WindowPrivate::findSupportedFormat(
    const std::vector<VkFormat>& candidates,
    VkImageTiling tiling,
    VkFormatFeatureFlags features)
{
    for (VkFormat format : candidates)
    {
        VkFormatProperties props;
        vkGetPhysicalDeviceFormatProperties(m_context.physicalDevice(), format, &props);

        if ((tiling == VK_IMAGE_TILING_LINEAR) &&
            ((props.linearTilingFeatures & features) == features))
        {
            return format;
        }
        else if ((tiling == VK_IMAGE_TILING_OPTIMAL) &&
            ((props.optimalTilingFeatures & features) == features))
        {
            return format;
        }
    }
    return VK_FORMAT_UNDEFINED;
}

///////////////////////////////////////////////////////////////////////////////

void WindowPrivate::frameReady()
{
#ifndef ANDROID
    assert(std::this_thread::get_id() == MAIN_THREAD_ID);
#endif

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
    }
    if (status == StatusDeviceReady)
    {
        recreateSwapChain();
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

    if (!m_pRenderer)
    {
        LogWarn(LOG_CAT_VIDEO, "[Window] Initializing a window without renderer");
        m_bRendererInitialized = false;
    }

    q->availablePhysicalDevices();

    if (m_context.m_physicalDevices.empty())
    {
        LogWarn(LOG_CAT_VIDEO, "[Window] No physical devices found");
        status = StatusFail;
        return;
    }

    if (m_context.m_physicalDeviceIndex < 0 || 
        m_context.m_physicalDeviceIndex >= m_context.m_physicalDevices.size()) {
        LogWarn(LOG_CAT_VIDEO, "[Window] Invalid physical device index; defaulting to 0");
        m_context.m_physicalDeviceIndex = 0;
    }

    LogDebugFormat(LOG_CAT_VIDEO, "Using physical device [%d]",
        m_context.m_physicalDeviceIndex);

    if (m_pRenderer)
        m_pRenderer->preInitResources();

    VkPhysicalDevice physDev = m_context.physicalDevice();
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
        //VK_KHR_MAINTENANCE1_EXTENSION_NAME
    };
    reqExts.push_back(VK_KHR_SWAPCHAIN_EXTENSION_NAME);
    for (const std::string& ext : reqExts)
    {
        bool found = false;
        for (const auto& supportedExtension : supportedExtensions)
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

    VkPhysicalDeviceFeatures2 deviceFeatures = { VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2 };
    deviceFeatures.features.samplerAnisotropy = VK_TRUE;
    deviceFeatures.features.sparseBinding = VK_FALSE;


    VkDeviceCreateInfo devInfo;
    memset(&devInfo, 0, sizeof(devInfo));
    devInfo.sType = VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO;
    devInfo.pNext = &deviceFeatures;
    devInfo.queueCreateInfoCount = gfxQueueFamilyIdx == presQueueFamilyIdx ? 1 : 2;
    devInfo.pQueueCreateInfos = queueInfo;
    devInfo.enabledExtensionCount = devExts.size();
    devInfo.ppEnabledExtensionNames = devExts.data();

    VkResult err = vkCreateDevice(physDev, &devInfo, nullptr, &m_context.m_pDevice);
    if (err == VK_ERROR_DEVICE_LOST) {
        LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to create device: %d", err);
        m_context.m_physicalDevices.clear();
        physDevProps.clear();
        status = StatusUninitialized;
        return;
    }
    if (err != VK_SUCCESS) {
        LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to create device: %d", err);
        status = StatusFail;
        return;
    }

    m_context.m_pDevFuncs = inst->deviceFunctions(m_context.m_pDevice);
    assert(m_context.m_pDevFuncs);

    VmaAllocatorCreateInfo allocatorInfo = {};
    allocatorInfo.physicalDevice = physDev;
    allocatorInfo.device = m_context.m_pDevice;
    allocatorInfo.instance = inst->vkInstance();
    VmaVulkanFunctions funcs = toVmaVulkanFunctions(m_context.m_pDevFuncs);
    allocatorInfo.pVulkanFunctions = &funcs;
    VersionNumber apiVersion = inst->apiVersion(); 
    for (const char* ext : devExts)
    {
        if (strcmp(ext, VK_KHR_DEDICATED_ALLOCATION_EXTENSION_NAME) == 0)
        {
            allocatorInfo.flags |= VMA_ALLOCATOR_CREATE_KHR_DEDICATED_ALLOCATION_BIT;
        }
        if (strcmp(ext, VK_KHR_BIND_MEMORY_2_EXTENSION_NAME) == 0)
        {
            allocatorInfo.flags |= VMA_ALLOCATOR_CREATE_KHR_BIND_MEMORY2_BIT;
        }
    }
    allocatorInfo.vulkanApiVersion = VK_MAKE_VERSION(apiVersion.major, apiVersion.minor, apiVersion.patch);

    err = vmaCreateAllocator(&allocatorInfo, &m_context.m_pAllocator);
    if (err != VK_SUCCESS)
    {
        LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to create Vulkan allocator: %d", err);
        status = StatusFail;
        return;
    }

    m_context.m_pDevFuncs->vkGetDeviceQueue(m_context.m_pDevice, gfxQueueFamilyIdx, 0, &m_context.m_pGfxQueue);
    if (gfxQueueFamilyIdx == presQueueFamilyIdx)
        presQueue = m_context.m_pGfxQueue;
    else
        m_context.m_pDevFuncs->vkGetDeviceQueue(m_context.m_pDevice, presQueueFamilyIdx, 0, &presQueue);


    VkCommandPoolCreateInfo poolInfo;
    memset(&poolInfo, 0, sizeof(poolInfo));
    poolInfo.sType = VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO;
    poolInfo.queueFamilyIndex = gfxQueueFamilyIdx;
    poolInfo.flags = VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT;
    err = m_context.m_pDevFuncs->vkCreateCommandPool(m_context.m_pDevice, &poolInfo, nullptr, &cmdPool);
    if (err != VK_SUCCESS) {
        LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to create command pool: %d", err);
        status = StatusFail;
        return;
    }
    if (gfxQueueFamilyIdx != presQueueFamilyIdx) {
        poolInfo.queueFamilyIndex = presQueueFamilyIdx;
        err = m_context.m_pDevFuncs->vkCreateCommandPool(m_context.m_pDevice, &poolInfo, nullptr, &presCmdPool);
        if (err != VK_SUCCESS) {
            LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to create command pool for present queue: %d", err);
            status = StatusFail;
            return;
        }
    }

    VkCommandBufferAllocateInfo commandBufferInfo = { VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO };
    commandBufferInfo.commandPool = cmdPool;
    commandBufferInfo.level = VK_COMMAND_BUFFER_LEVEL_PRIMARY;
    commandBufferInfo.commandBufferCount = 1;
    err = m_context.m_pDevFuncs->vkAllocateCommandBuffers(m_context.m_pDevice, &commandBufferInfo, &m_context.m_pTempCommandBuffer);
    if (err != VK_SUCCESS) {
        if (!checkDeviceLost(err))
            LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to allocate temp command buffer: %d", err);
        return;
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

    m_context.m_surfaceFormat.format = VK_FORMAT_B8G8R8A8_UNORM;
    m_context.m_surfaceFormat.colorSpace = VkColorSpaceKHR(0);

    if (!formats.empty() && formats[0].format != VK_FORMAT_UNDEFINED) 
    {
        m_context.m_surfaceFormat.format = formats[0].format;
        m_context.m_surfaceFormat.colorSpace = formats[0].colorSpace;
    }

    const std::vector<VkFormat> dsFormatCandidates =
    {
        VK_FORMAT_D24_UNORM_S8_UINT,
        VK_FORMAT_D32_SFLOAT_S8_UINT,
        VK_FORMAT_D16_UNORM_S8_UINT
    };

    m_context.m_depthFormat = findSupportedFormat(
        dsFormatCandidates, 
        VK_IMAGE_TILING_OPTIMAL,
        VK_FORMAT_FEATURE_DEPTH_STENCIL_ATTACHMENT_BIT);

    if (m_context.m_depthFormat == VK_FORMAT_UNDEFINED)
        LogWarn(LOG_CAT_VIDEO, "[Window] Unable to find an optimal depth-stencil format");

    LogTraceFormat(LOG_CAT_VIDEO, "Color format: %d Depth-stencil format: %d", 
        m_context.m_surfaceFormat.format, m_context.m_depthFormat);

    if (!createDefaultRenderPass())
        return;

    if (m_pRenderer)
    {
        m_pRenderer->initResources();
        m_bRendererInitialized = true;
    }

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
#if 0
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

    m_context.m_swapChainImageSize = { 
        static_cast<uint32_t>(q->drawableSize().width()),
        static_cast<uint32_t>(q->drawableSize().height()) 
    };

    if (m_context.m_swapChainImageSize.width == 0 ||
        m_context.m_swapChainImageSize.height == 0)
        return;

    m_context.m_pDevFuncs->vkDeviceWaitIdle(m_context.m_pDevice);

    VkPhysicalDevice physDev = m_context.physicalDevice();
    VkSurfaceCapabilitiesKHR surfaceCaps;
    vkGetPhysicalDeviceSurfaceCapabilitiesKHR(physDev, surface, &surfaceCaps);
    uint32_t reqBufferCount = m_context.m_swapChainBufferCount;
    if (surfaceCaps.maxImageCount)
        reqBufferCount = std::max(surfaceCaps.minImageCount, std::min(reqBufferCount, surfaceCaps.maxImageCount));

    VkExtent2D bufferSize = surfaceCaps.currentExtent;
    if (bufferSize.width == uint32_t(-1)) {
        assert(bufferSize.height == uint32_t(-1));
        bufferSize.width = m_context.m_swapChainImageSize.width;
        bufferSize.height = m_context.m_swapChainImageSize.height;
    }
    else {
        m_context.m_swapChainImageSize = { bufferSize.width, bufferSize.height };
    }

    VkCompositeAlphaFlagBitsKHR compositeAlpha =
        (surfaceCaps.supportedCompositeAlpha & VK_COMPOSITE_ALPHA_INHERIT_BIT_KHR)
        ? VK_COMPOSITE_ALPHA_INHERIT_BIT_KHR
        : VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR;
    
    VkImageUsageFlags usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT;
    //swapChainSupportsReadBack = (surfaceCaps.supportedUsageFlags & VK_IMAGE_USAGE_TRANSFER_SRC_BIT);
    //if (swapChainSupportsReadBack)
    //    usage |= VK_IMAGE_USAGE_TRANSFER_SRC_BIT;

    if (vkGetPhysicalDeviceSurfacePresentModesKHR) {
        uint32_t presentCount = 0;
        vkGetPhysicalDeviceSurfacePresentModesKHR(m_context.physicalDevice(),
                                                  surface, &presentCount, nullptr);
        std::vector<VkPresentModeKHR> presentModes(presentCount);
        vkGetPhysicalDeviceSurfacePresentModesKHR(m_context.physicalDevice(),
                                                  surface, &presentCount, presentModes.data());
        bool presentFound = false;
        for (const VkPresentModeKHR & mode : presentModes) {
            if (mode == this->presentMode) {
                presentFound = true;
                break;
            }
        }
        if (!presentFound)
            presentMode = VK_PRESENT_MODE_FIFO_KHR;
    }

    VkSwapchainKHR oldSwapChain = swapChain;
    VkSwapchainCreateInfoKHR swapChainInfo;
    memset(&swapChainInfo, 0, sizeof(swapChainInfo));
    swapChainInfo.sType = VK_STRUCTURE_TYPE_SWAPCHAIN_CREATE_INFO_KHR;
    swapChainInfo.surface = surface;
    swapChainInfo.minImageCount = reqBufferCount;
    swapChainInfo.imageFormat = m_context.m_surfaceFormat.format;
    swapChainInfo.imageColorSpace = m_context.m_surfaceFormat.colorSpace;
    swapChainInfo.imageExtent = bufferSize;
    swapChainInfo.imageArrayLayers = 1;
    swapChainInfo.imageUsage = usage;
    swapChainInfo.imageSharingMode = VK_SHARING_MODE_EXCLUSIVE;
    swapChainInfo.preTransform = surfaceCaps.currentTransform;
    swapChainInfo.compositeAlpha = compositeAlpha;
    swapChainInfo.presentMode = presentMode;
    swapChainInfo.clipped = true;
    swapChainInfo.oldSwapchain = oldSwapChain;

    LogTraceFormat(LOG_CAT_VIDEO, 
        "Creating new swap chain of %d buffers, size %dx%d", 
        reqBufferCount, bufferSize.width, bufferSize.height);

    VkSwapchainKHR newSwapChain = VK_NULL_HANDLE;
    VkResult err = vkCreateSwapchainKHR(m_context.m_pDevice, &swapChainInfo, nullptr, &newSwapChain);
    if (err != VK_SUCCESS) {
        LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to create swap chain: %d", err);
        return;
    }

    if (oldSwapChain)
        releaseSwapChain();

    swapChain = newSwapChain;

    uint32_t actualSwapChainBufferCount = 0;
    err = vkGetSwapchainImagesKHR(m_context.m_pDevice, swapChain, &actualSwapChainBufferCount, nullptr);
    if (err != VK_SUCCESS || actualSwapChainBufferCount < 2) {
        LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to get swapchain images: %d (count=%d)", err, actualSwapChainBufferCount);
        return;
    }
    LogTraceFormat(LOG_CAT_VIDEO, "Actual swap chain buffer count: %d (supportsReadback=%d)",
        actualSwapChainBufferCount, swapChainSupportsReadBack);
    if (actualSwapChainBufferCount > RenderingContext::MAX_SWAPCHAIN_BUFFER_COUNT) {
        LogWarnFormat(LOG_CAT_VIDEO, "[Window] Too many swapchain buffers (%d)", actualSwapChainBufferCount);
        return;
    }
    m_context.m_swapChainBufferCount = actualSwapChainBufferCount;
    VkImage swapChainImages[RenderingContext::MAX_SWAPCHAIN_BUFFER_COUNT];
    err = vkGetSwapchainImagesKHR(m_context.m_pDevice, swapChain, &actualSwapChainBufferCount, swapChainImages);
    if (err != VK_SUCCESS) {
        LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to get swapchain images: %d", err);
        return;
    }

    // depth+stencil buffer
    if (m_context.m_depthFormat != VK_FORMAT_UNDEFINED)
    {
        VkImageCreateInfo depthImageInfo = { VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO };
        depthImageInfo.imageType = VK_IMAGE_TYPE_2D;
        depthImageInfo.extent.width = m_context.m_swapChainImageSize.width;
        depthImageInfo.extent.height = m_context.m_swapChainImageSize.height;
        depthImageInfo.extent.depth = 1;
        depthImageInfo.mipLevels = 1;
        depthImageInfo.arrayLayers = 1;
        depthImageInfo.format = m_context.m_depthFormat;
        depthImageInfo.tiling = VK_IMAGE_TILING_OPTIMAL;
        depthImageInfo.initialLayout = VK_IMAGE_LAYOUT_UNDEFINED;
        depthImageInfo.usage = VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT;
        depthImageInfo.sharingMode = VK_SHARING_MODE_EXCLUSIVE;
        depthImageInfo.samples = VK_SAMPLE_COUNT_1_BIT;
        depthImageInfo.flags = 0;

        VmaAllocationCreateInfo depthImageAllocCreateInfo = {};
        depthImageAllocCreateInfo.usage = VMA_MEMORY_USAGE_GPU_ONLY;

        err = vmaCreateImage(m_context.m_pAllocator, &depthImageInfo, &depthImageAllocCreateInfo, &dsImage, &dsImageAlloc, nullptr);

        VkImageViewCreateInfo depthImageViewInfo = { VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO };
        depthImageViewInfo.image = dsImage;
        depthImageViewInfo.viewType = VK_IMAGE_VIEW_TYPE_2D;
        depthImageViewInfo.format = m_context.m_depthFormat;
        depthImageViewInfo.subresourceRange.aspectMask = VK_IMAGE_ASPECT_DEPTH_BIT;
        depthImageViewInfo.subresourceRange.baseMipLevel = 0;
        depthImageViewInfo.subresourceRange.levelCount = 1;
        depthImageViewInfo.subresourceRange.baseArrayLayer = 0;
        depthImageViewInfo.subresourceRange.layerCount = 1;

        err = m_context.m_pDevFuncs->vkCreateImageView(m_context.m_pDevice, &depthImageViewInfo, nullptr, &dsView);
    }

    VkFenceCreateInfo fenceInfo = { VK_STRUCTURE_TYPE_FENCE_CREATE_INFO, nullptr, VK_FENCE_CREATE_SIGNALED_BIT };

    for (int i = 0; i < m_context.m_swapChainBufferCount; ++i)
    {
        ImageResource& image(m_context.m_imageRes[i]);
        image.image = swapChainImages[i];

        VkImageViewCreateInfo imgViewInfo;
        memset(&imgViewInfo, 0, sizeof(imgViewInfo));
        imgViewInfo.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO;
        imgViewInfo.image = swapChainImages[i];
        imgViewInfo.viewType = VK_IMAGE_VIEW_TYPE_2D;
        imgViewInfo.format = m_context.m_surfaceFormat.format;
        imgViewInfo.components.r = VK_COMPONENT_SWIZZLE_R;
        imgViewInfo.components.g = VK_COMPONENT_SWIZZLE_G;
        imgViewInfo.components.b = VK_COMPONENT_SWIZZLE_B;
        imgViewInfo.components.a = VK_COMPONENT_SWIZZLE_A;
        imgViewInfo.subresourceRange.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
        imgViewInfo.subresourceRange.levelCount = imgViewInfo.subresourceRange.layerCount = 1;
        err = m_context.m_pDevFuncs->vkCreateImageView(m_context.m_pDevice, &imgViewInfo, nullptr, &image.imageView);

        if (err != VK_SUCCESS) {
            LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to create swapchain image view %d: %d", i, err);
            return;
        }
        err = m_context.m_pDevFuncs->vkCreateFence(m_context.m_pDevice, &fenceInfo, nullptr, &image.cmdFence);
        if (err != VK_SUCCESS) {
            LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to create command buffer fence: %d", err);
            return;
        }
        image.cmdFenceWaitable = true; // fence was created in signaled state
        VkImageView views[2] = { image.imageView, dsView };
        VkFramebufferCreateInfo fbInfo;
        memset(&fbInfo, 0, sizeof(fbInfo));
        fbInfo.sType = VK_STRUCTURE_TYPE_FRAMEBUFFER_CREATE_INFO;
        fbInfo.renderPass = m_context.m_pMainRenderPass;
        fbInfo.attachmentCount = 2;
        fbInfo.pAttachments = views;
        fbInfo.width = m_context.m_swapChainImageSize.width;
        fbInfo.height = m_context.m_swapChainImageSize.height;
        fbInfo.layers = 1;
        VkResult err = m_context.m_pDevFuncs->vkCreateFramebuffer(m_context.m_pDevice, &fbInfo, nullptr, &image.fb);
        if (err != VK_SUCCESS) {
            LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to create framebuffer: %d", err);
            return;
        }

        if (gfxQueueFamilyIdx != presQueueFamilyIdx)
        {
            //todo(jbltx) Create other command buffer and image memory barrier for other queue
        }
    }

    m_context.m_currentImage = 0;

    VkSemaphoreCreateInfo semInfo = { VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO, nullptr, 0 };

    for (int i = 0; i < frameLag; ++i)
    {
        FrameResources& frame(frameRes[i]);
        frame.imageAcquired = false;
        frame.imageSemWaitable = false;
        m_context.m_pDevFuncs->vkCreateFence(m_context.m_pDevice, &fenceInfo, nullptr, &frame.fence);
        frame.fenceWaitable = true; // fence was created in signaled state
        m_context.m_pDevFuncs->vkCreateSemaphore(m_context.m_pDevice, &semInfo, nullptr, &frame.imageSem);
        m_context.m_pDevFuncs->vkCreateSemaphore(m_context.m_pDevice, &semInfo, nullptr, &frame.drawSem);
        if (gfxQueueFamilyIdx != presQueueFamilyIdx)
            m_context.m_pDevFuncs->vkCreateSemaphore(m_context.m_pDevice, &semInfo, nullptr, &frame.presTransSem);
    }

    currentFrame = 0;

    if (m_pRenderer)
        m_pRenderer->initSwapChainResources();

    status = StatusReady;
}

///////////////////////////////////////////////////////////////////////////////


void WindowPrivate::releaseSwapChain() noexcept
{
    if (!m_context.m_pDevice || !swapChain) // do not rely on 'status', a half done init must be cleaned properly too
        return;
    LogTrace(LOG_CAT_VIDEO, "Releasing swapchain");
    m_context.m_pDevFuncs->vkDeviceWaitIdle(m_context.m_pDevice);
    if (m_pRenderer) {
        m_pRenderer->releaseSwapChainResources();
        m_context.m_pDevFuncs->vkDeviceWaitIdle(m_context.m_pDevice);
    }
    for (int i = 0; i < frameLag; ++i) {
        FrameResources& frame(frameRes[i]);
        if (frame.fence) {
            if (frame.fenceWaitable)
                m_context.m_pDevFuncs->vkWaitForFences(m_context.m_pDevice, 1, &frame.fence, VK_TRUE, UINT64_MAX);
            m_context.m_pDevFuncs->vkDestroyFence(m_context.m_pDevice, frame.fence, nullptr);
            frame.fence = VK_NULL_HANDLE;
            frame.fenceWaitable = false;
        }
        if (frame.imageSem) {
            m_context.m_pDevFuncs->vkDestroySemaphore(m_context.m_pDevice, frame.imageSem, nullptr);
            frame.imageSem = VK_NULL_HANDLE;
        }
        if (frame.drawSem) {
            m_context.m_pDevFuncs->vkDestroySemaphore(m_context.m_pDevice, frame.drawSem, nullptr);
            frame.drawSem = VK_NULL_HANDLE;
        }
        if (frame.presTransSem) {
            m_context.m_pDevFuncs->vkDestroySemaphore(m_context.m_pDevice, frame.presTransSem, nullptr);
            frame.presTransSem = VK_NULL_HANDLE;
        }
    }
    for (int i = 0; i < m_context.m_swapChainBufferCount; ++i) {
        ImageResource& image(m_context.m_imageRes[i]);
        if (image.cmdFence) {
            if (image.cmdFenceWaitable)
                m_context.m_pDevFuncs->vkWaitForFences(m_context.m_pDevice, 1, &image.cmdFence, VK_TRUE, UINT64_MAX);
            m_context.m_pDevFuncs->vkDestroyFence(m_context.m_pDevice, image.cmdFence, nullptr);
            image.cmdFence = VK_NULL_HANDLE;
            image.cmdFenceWaitable = false;
        }
        if (image.fb) {
            m_context.m_pDevFuncs->vkDestroyFramebuffer(m_context.m_pDevice, image.fb, nullptr);
            image.fb = VK_NULL_HANDLE;
        }
        if (image.imageView) {
            m_context.m_pDevFuncs->vkDestroyImageView(m_context.m_pDevice, image.imageView, nullptr);
            image.imageView = VK_NULL_HANDLE;
        }
        if (image.cmdBuf) {
            m_context.m_pDevFuncs->vkFreeCommandBuffers(m_context.m_pDevice, cmdPool, 1, &image.cmdBuf);
            image.cmdBuf = VK_NULL_HANDLE;
        }
        if (image.presTransCmdBuf) {
            m_context.m_pDevFuncs->vkFreeCommandBuffers(m_context.m_pDevice, presCmdPool, 1, &image.presTransCmdBuf);
            image.presTransCmdBuf = VK_NULL_HANDLE;
        }
        if (image.msaaImageView) {
            m_context.m_pDevFuncs->vkDestroyImageView(m_context.m_pDevice, image.msaaImageView, nullptr);
            image.msaaImageView = VK_NULL_HANDLE;
        }
        if (image.msaaImage) {
            m_context.m_pDevFuncs->vkDestroyImage(m_context.m_pDevice, image.msaaImage, nullptr);
            image.msaaImage = VK_NULL_HANDLE;
        }
    }

    if (dsView) {
        m_context.m_pDevFuncs->vkDestroyImageView(m_context.m_pDevice, dsView, nullptr);
        dsView = VK_NULL_HANDLE;
    }
    if (dsImage) {
        vmaDestroyImage(m_context.m_pAllocator, dsImage, dsImageAlloc);
        dsImage = VK_NULL_HANDLE;
    }
    if (dsMem) {
        m_context.m_pDevFuncs->vkFreeMemory(m_context.m_pDevice, dsMem, nullptr);
        dsMem = VK_NULL_HANDLE;
    }
    if (swapChain) {
        vkDestroySwapchainKHR(m_context.m_pDevice, swapChain, nullptr);
        swapChain = VK_NULL_HANDLE;
    }
    if (status == StatusReady)
        status = StatusDeviceReady;
}

///////////////////////////////////////////////////////////////////////////////

void WindowPrivate::render()
{
    if (!swapChain || !framePending)
        return;

    ImageResource& image(m_context.m_imageRes[m_context.m_currentImage]);

    if (m_pRenderer && m_bRendererInitialized)
    {
        CameraComponent cam;
        std::vector<CameraComponent*> cams = { &cam }; //todo(jbltx) populate the list
        m_pRenderer->render(cams);
        frameReady();
    }
    else
    {
        VkClearColorValue clearColor = { { 0.0f, 0.0f, 0.0f, 1.0f } };
        VkClearDepthStencilValue clearDS = { 1.0f, 0 };
        VkClearValue clearValues[3];
        memset(clearValues, 0, sizeof(clearValues));
        clearValues[0].color = clearValues[2].color = clearColor;
        clearValues[1].depthStencil = clearDS;

        VkRenderPassBeginInfo rpBeginInfo;
        memset(&rpBeginInfo, 0, sizeof(rpBeginInfo));
        rpBeginInfo.sType = VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO;
        rpBeginInfo.renderPass = m_context.m_pMainRenderPass;
        rpBeginInfo.framebuffer = image.fb;
        rpBeginInfo.renderArea.extent.width = m_context.m_swapChainImageSize.width;
        rpBeginInfo.renderArea.extent.height = m_context.m_swapChainImageSize.height;
        rpBeginInfo.clearValueCount = sampleCount > VK_SAMPLE_COUNT_1_BIT ? 3 : 2;
        rpBeginInfo.pClearValues = clearValues;
        m_context.m_pDevFuncs->vkCmdBeginRenderPass(image.cmdBuf, &rpBeginInfo, VK_SUBPASS_CONTENTS_INLINE);

        //todo(jbltx) Render a text : "No Renderer available"

        m_context.m_pDevFuncs->vkCmdEndRenderPass(image.cmdBuf);

        frameReady();
    }
}

///////////////////////////////////////////////////////////////////////////////

void WindowPrivate::reset() noexcept
{
    if (!m_context.m_pDevice) // do not rely on 'status', a half done init must be cleaned properly too
        return;

    LogTrace(LOG_CAT_VIDEO, "[Window] reset");
    m_context.m_pDevFuncs->vkDeviceWaitIdle(m_context.m_pDevice);
    if (m_pRenderer) {
        m_pRenderer->releaseResources();
        m_context.m_pDevFuncs->vkDeviceWaitIdle(m_context.m_pDevice);
    }

    if (m_context.m_pMainRenderPass)
    {
        m_context.m_pDevFuncs->vkDestroyRenderPass(m_context.m_pDevice, m_context.m_pMainRenderPass, nullptr);
        m_context.m_pMainRenderPass = VK_NULL_HANDLE;
    }

    if (m_context.m_pTempCommandBuffer)
    {
        m_context.m_pDevFuncs->vkFreeCommandBuffers(m_context.m_pDevice, cmdPool, 1, &m_context.m_pTempCommandBuffer);
        m_context.m_pTempCommandBuffer = VK_NULL_HANDLE;
    }

    if (cmdPool) 
    {
        m_context.m_pDevFuncs->vkDestroyCommandPool(m_context.m_pDevice, cmdPool, nullptr);
        cmdPool = VK_NULL_HANDLE;
    }

    if (presCmdPool) 
    {
        m_context.m_pDevFuncs->vkDestroyCommandPool(m_context.m_pDevice, presCmdPool, nullptr);
        presCmdPool = VK_NULL_HANDLE;
    }

    if (m_context.m_pAllocator != VK_NULL_HANDLE)
    {
        vmaDestroyAllocator(m_context.m_pAllocator);
        m_context.m_pAllocator = nullptr;
    }

    if (m_context.m_pDevice)
    {
        m_context.m_pDevFuncs->vkDestroyDevice(m_context.m_pDevice, nullptr);
        delete m_context.m_pDevFuncs;
        m_context.m_pDevFuncs = nullptr;
        m_context.m_pDevice = VK_NULL_HANDLE;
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

std::vector<VkExtensionProperties> WindowPrivate::supportedDeviceExtensions()
{
    availablePhysicalDevices();
    if (m_context.m_physicalDevices.empty()) {
        LogWarn(LOG_CAT_VIDEO, "[Window] No physical devices found");
        return std::vector<VkExtensionProperties>();
    }
    VkPhysicalDevice physDev = m_context.m_physicalDevices.at(m_context.m_physicalDeviceIndex);
    if (supportedDevExtensions.find(physDev) != supportedDevExtensions.end())
        return supportedDevExtensions.at(physDev);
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
            supportedDevExtensions[physDev] = extProps;
            return extProps;
        }
    }
    LogWarnFormat(LOG_CAT_VIDEO, "[Window] Failed to query device extension count: %d", err);
    return std::vector<VkExtensionProperties>();
}

///////////////////////////////////////////////////////////////////////////////

void WindowPrivate::switchToRenderPipeline(IRenderPipeline* pipeline)
{
    /*if (framePending)
    {
        render();
        m_context.m_pDevFuncs->vkDeviceWaitIdle(m_context.m_pDevice);
    }
    releaseSwapChain();
    reset();
    if (m_pRenderer)
        m_pRenderer->setRenderingContext(nullptr);*/
    m_pRenderer = pipeline;
    m_pRenderer->setRenderingContext(&m_context);
    /*ensureStarted();*/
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
