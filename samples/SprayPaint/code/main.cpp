#include <KeplerEngine/Application.h>
#include <SDL2/SDL_main.h>

#include "GameManager.h"

using namespace KeplerEngine;

int main(int argc, char *argv[])
{
    Application app(argc, argv);

    GameManager game;
    app.setGameManager(&game);

    return app.exec();
}


#ifdef OLD2
#define VOLK_IMPLEMENTATION
#include <volk.h>

#include <SDL.h>
#include <SDL_vulkan.h>

#include <vector>
#include <cassert>
#include <iostream>
#include <set>

#include "AppInfo.h"

static void s_outputFunction(void *userdata, int category, SDL_LogPriority priority, const char *message)
{
    std::cout << message << std::endl;
}

int main(int argc, char **argv)
{
    const int MAX_CONCURRENT_FRAME_COUNT = 2;

    std::vector<const char*> layerNames = {
#if !NDEBUG
    // "VK_LAYER_KHRONOS_validation"
    #if ANDROID
        "VK_LAYER_LUNARG_core_validation",
        "VK_LAYER_LUNARG_parameter_validation"
    #endif
#endif
    };

    std::vector<const char*> extensionNames = {
        // VK_EXT_DEBUG_UTILS_EXTENSION_NAME
        VK_EXT_DEBUG_REPORT_EXTENSION_NAME,
#if !NDEBUG
        // VK_EXT_VALIDATION_FEATURES_EXTENSION_NAME,
#endif
    };

    std::vector<const char*> deviceExtensionNames = {
        VK_KHR_SWAPCHAIN_EXTENSION_NAME,
    };

    std::vector<const char*> deviceLayerNames(0);

    SDL_LogSetOutputFunction(s_outputFunction, nullptr);

    SDL_Window* window = nullptr;
    if (SDL_Init(SDL_INIT_EVERYTHING) != 0)
    {
        SDL_LogError(SDL_LOG_CATEGORY_ERROR, "Unable to initialize video driver : %s", SDL_GetError());
        return -1;
    }

    VkResult result = volkInitialize();
    if (result != VK_SUCCESS)
    {
        SDL_LogError(SDL_LOG_CATEGORY_ERROR, "Unable to dispatch Vulkan entrypoints : error code %d", result);
        SDL_Quit();
        return -1;
    }

    window = SDL_CreateWindow(PRODUCT_INTERNAL_NAME, SDL_WINDOWPOS_CENTERED, SDL_WINDOWPOS_CENTERED, 800, 600, SDL_WINDOW_VULKAN | SDL_WINDOW_RESIZABLE | SDL_WINDOW_SHOWN);

    if (window == nullptr)
    {
        std::cout << SDL_GetError() << std::endl;
        SDL_LogError(SDL_LOG_CATEGORY_ERROR, "Unable to create window : %s", SDL_GetError());
        SDL_Quit();
        return  -1;
    }

    uint32_t apiVersion = 0;
    vkEnumerateInstanceVersion(&apiVersion);

    uint32_t layerCount = 0;
    std::vector<VkLayerProperties> layerProps;
    vkEnumerateInstanceLayerProperties(&layerCount, nullptr);
    layerProps.reserve(layerCount);
    vkEnumerateInstanceLayerProperties(&layerCount, layerProps.data());
    std::set<std::string> layer_names;
    SDL_LogVerbose(SDL_LOG_CATEGORY_TEST, "Found %d Layer(s)", layerCount);
    for (const auto &layer : layerProps) layer_names.insert(layer.layerName);
    for (const auto &name : layer_names) {
        SDL_LogVerbose(SDL_LOG_CATEGORY_TEST, "Found Layer : %s", name.c_str());
    }

    uint32_t extCount = 0;
    std::vector<VkExtensionProperties> extProps;
    vkEnumerateInstanceExtensionProperties(nullptr, &extCount, nullptr);
    extProps.resize(extCount);
    vkEnumerateInstanceExtensionProperties(nullptr, &extCount, extProps.data());
    SDL_LogVerbose(SDL_LOG_CATEGORY_TEST, "Found %d Extension(s)", extCount);
    std::set<std::string> ext_names;
    for (const auto &ext : extProps) ext_names.insert(ext.extensionName);
    for (const auto &name : ext_names) {
        SDL_LogVerbose(SDL_LOG_CATEGORY_TEST, "Found Extension : %s", name.c_str());
    }

    uint32_t sdlExtCount = 0;
    SDL_Vulkan_GetInstanceExtensions(window, &sdlExtCount, nullptr);
    size_t additional_extension_count = extensionNames.size();
    extensionNames.resize(additional_extension_count + sdlExtCount);
    SDL_Vulkan_GetInstanceExtensions(window, &sdlExtCount, extensionNames.data() + additional_extension_count);

    SDL_LogVerbose(SDL_LOG_CATEGORY_TEST, "Extensions used:\n================");
    for (const char *name : extensionNames)
    {
        SDL_LogVerbose(SDL_LOG_CATEGORY_TEST, "- %s", name);
    }

    VkApplicationInfo appInfo{};
    appInfo.sType = VK_STRUCTURE_TYPE_APPLICATION_INFO;
    appInfo.apiVersion = VK_API_VERSION_1_0;
    appInfo.pApplicationName = "vkSpray";
    appInfo.applicationVersion = 0;

    VkInstance instance = VK_NULL_HANDLE;
    VkInstanceCreateInfo instanceInfo{};
    instanceInfo.sType = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO;
    instanceInfo.pApplicationInfo = &appInfo;
    instanceInfo.enabledLayerCount = static_cast<uint32_t>(layerNames.size());
    instanceInfo.enabledExtensionCount = static_cast<uint32_t>(extensionNames.size());
    instanceInfo.ppEnabledLayerNames = layerNames.data();
    instanceInfo.ppEnabledExtensionNames = extensionNames.data();

    VkResult vkResult = vkCreateInstance(&instanceInfo, nullptr, &instance);
    if (vkResult != VK_SUCCESS)
    {
        SDL_LogError(SDL_LOG_CATEGORY_ERROR, "Unable to create Vulkan instance : error code %d", vkResult);
        SDL_DestroyWindow(window);
        SDL_Quit();
        return -1;
    }
    SDL_LogVerbose(SDL_LOG_CATEGORY_TEST, "Vulkan instance created");
    volkLoadInstance(instance);

    // volkLoadDevice(VkDevice device);

    SDL_LogVerbose(SDL_LOG_CATEGORY_TEST, "Running main loop");
    SDL_Event event;
    bool running = true;
    while (running)
    {
        while (SDL_PollEvent(&event) > 0)
        {
            if (event.type == SDL_QUIT)
                running = false;
        }
    }

    vkDestroyInstance(instance, nullptr);

    SDL_DestroyWindow(window);

    SDL_Quit();

    return 0;
}
#endif


#ifdef OLD
#include <SDL.h>
#include <SDL_vulkan.h>
//
#include <vulkan/vulkan.h>
//#include <openvr/openvr.h>
//
#include <vector>
#include <cassert>
#include <iostream>
#include <set>
//#include <thread>

#include "AppInfo.h"


#define VK_ASSERT(x) \
{ VkResult vkResult0 = x; assert(vkResult0 == VK_SUCCESS); (void)vkResult0; }


int main(int argc, char *argv[])
{
    const int MAX_CONCURRENT_FRAME_COUNT = 2;
    
    std::vector<const char*> layerNames = {
#if KEPLER_DEBUG
        "VK_LAYER_KHRONOS_validation"
#endif
    };
    
    std::vector<const char*> extensionNames = {
        VK_EXT_DEBUG_UTILS_EXTENSION_NAME,
#if KEPLER_DEBUG
        VK_EXT_VALIDATION_FEATURES_EXTENSION_NAME,
#endif
    };
    
    std::vector<const char*> deviceExtensionNames = {
        // VK_KHR_MULTIVIEW_EXTENSION_NAME,
        VK_KHR_SWAPCHAIN_EXTENSION_NAME,
        // VK_NV_RAY_TRACING_EXTENSION_NAME,
    };
    
    std::vector<const char*> deviceLayerNames(0);
    
    SDL_Window* window = nullptr;
    if (SDL_Init(SDL_INIT_EVERYTHING) != 0)
    {
        std::cout << SDL_GetError() << std::endl;
        return -1;
    }
    window = SDL_CreateWindow("vkSpray", SDL_WINDOWPOS_CENTERED, SDL_WINDOWPOS_CENTERED, 800, 600, SDL_WINDOW_VULKAN | SDL_WINDOW_RESIZABLE | SDL_WINDOW_SHOWN);
    
    if (window == nullptr)
    {
        std::cout << SDL_GetError() << std::endl;
        SDL_Quit();
        return  -1;
    }
    
    uint32_t sdlExtCount = 0;
    SDL_Vulkan_GetInstanceExtensions(window, &sdlExtCount, nullptr);
    size_t additional_extension_count = extensionNames.size();
    extensionNames.resize(additional_extension_count + sdlExtCount);
    SDL_Vulkan_GetInstanceExtensions(window, &sdlExtCount, extensionNames.data() + additional_extension_count);
    
    std::cout << std::endl << "Extensions used:\n================" << std::endl;
    for (const char *name : extensionNames)
    {
        std::cout << "- " << name << std::endl;
    }
    
    VkApplicationInfo appInfo{};
    appInfo.sType = VK_STRUCTURE_TYPE_APPLICATION_INFO;
    appInfo.apiVersion = VK_MAKE_VERSION(1,2,148);
    appInfo.pApplicationName = "vkSpray";
    appInfo.applicationVersion = VK_MAKE_VERSION(0,1,0);
    
    VkInstance instance = VK_NULL_HANDLE;
    VkInstanceCreateInfo instanceInfo{};
    instanceInfo.sType = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO;
    instanceInfo.pApplicationInfo = &appInfo;
    instanceInfo.enabledLayerCount = static_cast<uint32_t>(layerNames.size());
    instanceInfo.enabledExtensionCount = static_cast<uint32_t>(extensionNames.size());
    instanceInfo.ppEnabledLayerNames = layerNames.data();
    instanceInfo.ppEnabledExtensionNames = extensionNames.data();
    
    VkResult vkResult = vkCreateInstance(&instanceInfo, nullptr, &instance);
    if (vkResult != VK_SUCCESS)
    {
        SDL_DestroyWindow(window);
        SDL_Quit();
        return -1;
    }
    
    VkSurfaceKHR surface = VK_NULL_HANDLE;
    SDL_bool surfaceCreated = SDL_Vulkan_CreateSurface(window, instance, &surface);
    assert(surfaceCreated == SDL_TRUE && surface != VK_NULL_HANDLE);
    
    uint32_t physicalDeviceCount = 0;
    vkEnumeratePhysicalDevices(instance, &physicalDeviceCount, nullptr);
    std::vector<VkPhysicalDevice> physicalDevices(physicalDeviceCount);
    vkEnumeratePhysicalDevices(instance, &physicalDeviceCount, physicalDevices.data());
    
    uint32_t score = 0;
    VkPhysicalDevice chosenPhysicalDevice;
    VkPhysicalDeviceProperties chosenPhysicalDeviceProperties;
    std::cout << std::endl << "Physical devices:\n================" << std::endl;
    for (const VkPhysicalDevice& physicalDevice : physicalDevices)
    {
        uint32_t deviceExtCount = 0;
        vkEnumerateDeviceExtensionProperties(physicalDevice, nullptr, &deviceExtCount, nullptr);
        std::vector<VkExtensionProperties> physicalDeviceExtensions(deviceExtCount);
        vkEnumerateDeviceExtensionProperties(physicalDevice, nullptr, &deviceExtCount, physicalDeviceExtensions.data());
        
        std::set<std::string> requiredExtensions(deviceExtensionNames.begin(), deviceExtensionNames.end());
        for (const auto& ext : physicalDeviceExtensions)
        {
            requiredExtensions.erase(ext.extensionName);
        }
        
        if (!requiredExtensions.empty())
            continue;
        
        VkPhysicalDeviceProperties physicalDeviceProperties{};
        vkGetPhysicalDeviceProperties(physicalDevice, &physicalDeviceProperties);
        std::cout << "- " << physicalDeviceProperties.deviceName << std::endl;
        if (score < physicalDeviceProperties.limits.maxFramebufferWidth)
        {
            chosenPhysicalDevice = physicalDevice;
            chosenPhysicalDeviceProperties = physicalDeviceProperties;
            score = physicalDeviceProperties.limits.maxFramebufferWidth;
        }
    }
    
    assert(score > 0);
    std::cout << std::endl << "Chosen Physical Device : " << chosenPhysicalDeviceProperties.deviceName << std::endl;
    
    
    
    uint32_t queueFamilyPropertyCount = 0;
    vkGetPhysicalDeviceQueueFamilyProperties(chosenPhysicalDevice, &queueFamilyPropertyCount, nullptr);
    std::vector<VkQueueFamilyProperties> queueFamilyProperties(queueFamilyPropertyCount);
    vkGetPhysicalDeviceQueueFamilyProperties(chosenPhysicalDevice, &queueFamilyPropertyCount, queueFamilyProperties.data());
    
    uint32_t graphicsQueueFamilyIndex = UINT32_MAX;
    uint32_t presentQueueFamilyIndex = UINT32_MAX;
    
    for (size_t i = 0; i < queueFamilyProperties.size(); i++)
    {
        VkBool32 surfaceIsSupported = VK_FALSE;
        vkGetPhysicalDeviceSurfaceSupportKHR(chosenPhysicalDevice, i, surface, &surfaceIsSupported);
        
        if (presentQueueFamilyIndex == UINT32_MAX && surfaceIsSupported)
        {
            presentQueueFamilyIndex = static_cast<uint32_t>(i);
        }
        
        if (graphicsQueueFamilyIndex == UINT32_MAX && queueFamilyProperties[i].queueFlags & VK_QUEUE_GRAPHICS_BIT)
        {
            graphicsQueueFamilyIndex = static_cast<uint32_t>(i);
        }
        
        if (presentQueueFamilyIndex != UINT32_MAX && graphicsQueueFamilyIndex != UINT32_MAX)
        {
            break;
        }
    }
    
    assert(presentQueueFamilyIndex != UINT32_MAX);
    assert(graphicsQueueFamilyIndex != UINT32_MAX);
    
    std::set<uint32_t> familyIndices = { presentQueueFamilyIndex, graphicsQueueFamilyIndex };
    std::vector<VkDeviceQueueCreateInfo> deviceQueueInfos;
    for (const uint32_t &familyIndex : familyIndices)
    {
        float queuePriorities = 1.0f;
        VkDeviceQueueCreateInfo deviceQueueInfo{};
        deviceQueueInfo.sType = VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO;
        deviceQueueInfo.pQueuePriorities = &queuePriorities;
        deviceQueueInfo.queueCount = 1;
        deviceQueueInfo.queueFamilyIndex = familyIndex;
        deviceQueueInfos.push_back(deviceQueueInfo);
    }
    
    VkPhysicalDeviceFeatures features{};
    
    VkDevice device = VK_NULL_HANDLE;
    VkDeviceCreateInfo deviceInfo{};
    deviceInfo.sType = VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO;
    deviceInfo.enabledExtensionCount = static_cast<uint32_t>(deviceExtensionNames.size());
    deviceInfo.enabledLayerCount = static_cast<uint32_t>(deviceLayerNames.size());
    deviceInfo.ppEnabledExtensionNames = deviceExtensionNames.data();
    deviceInfo.ppEnabledLayerNames = deviceLayerNames.data();
    deviceInfo.queueCreateInfoCount = static_cast<uint32_t>(deviceQueueInfos.size());
    deviceInfo.pQueueCreateInfos = deviceQueueInfos.data();
    deviceInfo.pEnabledFeatures = &features;
    VK_ASSERT(vkCreateDevice(chosenPhysicalDevice, &deviceInfo, nullptr, &device));
    
    VkQueue graphicsQueue = VK_NULL_HANDLE;
    vkGetDeviceQueue(device, graphicsQueueFamilyIndex, 0, &graphicsQueue);
    assert(graphicsQueue != VK_NULL_HANDLE);
    
    VkQueue presentQueue = VK_NULL_HANDLE;
    vkGetDeviceQueue(device, presentQueueFamilyIndex, 0, &presentQueue);
    assert(presentQueue != VK_NULL_HANDLE);
    
    
    
    int width, height;
    SDL_Vulkan_GetDrawableSize(window, &width, &height);
    VkExtent2D swapChainExtent{};
    swapChainExtent.width = static_cast<uint32_t>(width);
    swapChainExtent.height = static_cast<uint32_t>(height);
    
    VkSurfaceCapabilitiesKHR surfaceCapabilities{};
    VK_ASSERT(vkGetPhysicalDeviceSurfaceCapabilitiesKHR(chosenPhysicalDevice, surface, &surfaceCapabilities));
    uint32_t imageCount = surfaceCapabilities.minImageCount + 1;
    
    uint32_t presentModeCount = 0;
    vkGetPhysicalDeviceSurfacePresentModesKHR(chosenPhysicalDevice, surface, &presentModeCount, nullptr);
    std::vector<VkPresentModeKHR> presentModes(presentModeCount);
    vkGetPhysicalDeviceSurfacePresentModesKHR(chosenPhysicalDevice, surface, &presentModeCount, presentModes.data());
    
    VkPresentModeKHR presentMode = VK_PRESENT_MODE_FIFO_KHR;
    for (VkPresentModeKHR pm : presentModes)
    {
        if (pm == VK_PRESENT_MODE_MAILBOX_KHR)
        {
            presentMode = pm;
            break;
        }
    }
    
    VkSwapchainCreateInfoKHR swapchainInfo{};
    swapchainInfo.sType = VK_STRUCTURE_TYPE_SWAPCHAIN_CREATE_INFO_KHR;
    swapchainInfo.oldSwapchain = VK_NULL_HANDLE;
    swapchainInfo.surface = surface;
    swapchainInfo.minImageCount = imageCount;
    swapchainInfo.imageFormat = VK_FORMAT_B8G8R8A8_SRGB;
    swapchainInfo.imageColorSpace = VK_COLOR_SPACE_SRGB_NONLINEAR_KHR;
    swapchainInfo.imageExtent = swapChainExtent;
    swapchainInfo.imageArrayLayers = 1;
    swapchainInfo.imageUsage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT;
    swapchainInfo.presentMode = presentMode;
    swapchainInfo.compositeAlpha = VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR;
    swapchainInfo.clipped = VK_TRUE;
    swapchainInfo.preTransform = surfaceCapabilities.currentTransform;
    
    VkSwapchainKHR swapChain = VK_NULL_HANDLE;
    VK_ASSERT(vkCreateSwapchainKHR(device, &swapchainInfo, nullptr, &swapChain));
    
    VK_ASSERT(vkGetSwapchainImagesKHR(device, swapChain, &imageCount, nullptr));
    std::vector<VkImage> swapChainImages(imageCount);
    VK_ASSERT(vkGetSwapchainImagesKHR(device, swapChain, &imageCount, swapChainImages.data()));
    
    std::vector<VkImageView> swapChainImageViews;
    swapChainImageViews.resize(swapChainImages.size());
    for (size_t i = 0; i < swapChainImages.size(); i++) {
        VkImageViewCreateInfo imgViewInfo{};
        imgViewInfo.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO;
        imgViewInfo.image = swapChainImages[i];
        imgViewInfo.viewType = VK_IMAGE_VIEW_TYPE_2D;
        imgViewInfo.format = VK_FORMAT_B8G8R8A8_SRGB;
        imgViewInfo.components.r = VK_COMPONENT_SWIZZLE_IDENTITY;
        imgViewInfo.components.g = VK_COMPONENT_SWIZZLE_IDENTITY;
        imgViewInfo.components.b = VK_COMPONENT_SWIZZLE_IDENTITY;
        imgViewInfo.components.a = VK_COMPONENT_SWIZZLE_IDENTITY;
        imgViewInfo.subresourceRange.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
        imgViewInfo.subresourceRange.baseMipLevel = 0;
        imgViewInfo.subresourceRange.levelCount = 1;
        imgViewInfo.subresourceRange.baseArrayLayer = 0;
        imgViewInfo.subresourceRange.layerCount = 1;
        VK_ASSERT(vkCreateImageView(device, &imgViewInfo, nullptr, &swapChainImageViews[i]));
    }
    
    
    VkAttachmentDescription colorAttachment{};
    colorAttachment.format = VK_FORMAT_B8G8R8A8_SRGB;
    colorAttachment.samples = VK_SAMPLE_COUNT_1_BIT;
    colorAttachment.loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR;
    colorAttachment.storeOp = VK_ATTACHMENT_STORE_OP_STORE;
    colorAttachment.stencilLoadOp = VK_ATTACHMENT_LOAD_OP_DONT_CARE;
    colorAttachment.stencilStoreOp = VK_ATTACHMENT_STORE_OP_DONT_CARE;
    colorAttachment.initialLayout = VK_IMAGE_LAYOUT_UNDEFINED;
    colorAttachment.finalLayout = VK_IMAGE_LAYOUT_PRESENT_SRC_KHR;
    
    VkAttachmentReference colorAttachmentRef{};
    colorAttachmentRef.attachment = 0;
    colorAttachmentRef.layout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
    
    VkSubpassDescription subpass{};
    subpass.pipelineBindPoint = VK_PIPELINE_BIND_POINT_GRAPHICS;
    subpass.colorAttachmentCount = 1;
    subpass.pColorAttachments = &colorAttachmentRef;
    
    VkRenderPass renderPass = VK_NULL_HANDLE;
    VkPipelineLayout pipelineLayout = VK_NULL_HANDLE;
    
    VkRenderPassCreateInfo renderPassInfo{};
    renderPassInfo.sType = VK_STRUCTURE_TYPE_RENDER_PASS_CREATE_INFO;
    renderPassInfo.attachmentCount = 1;
    renderPassInfo.pAttachments = &colorAttachment;
    renderPassInfo.subpassCount = 1;
    renderPassInfo.pSubpasses = &subpass;
    
    VK_ASSERT(vkCreateRenderPass(device, &renderPassInfo, nullptr, &renderPass));
    
    
    
    
    std::vector<VkFramebuffer> swapChainFramebuffers;
    swapChainFramebuffers.resize(swapChainImageViews.size());
    for (size_t i = 0; i < swapChainImageViews.size(); i++)
    {
        VkImageView attachments[] = {
            swapChainImageViews[i]
        };
        VkFramebufferCreateInfo framebufferInfo{};
        framebufferInfo.sType = VK_STRUCTURE_TYPE_FRAMEBUFFER_CREATE_INFO;
        framebufferInfo.renderPass = renderPass;
        framebufferInfo.attachmentCount = 1;
        framebufferInfo.pAttachments = attachments;
        framebufferInfo.width = swapChainExtent.width;
        framebufferInfo.height = swapChainExtent.height;
        framebufferInfo.layers = 1;
        
        VK_ASSERT(vkCreateFramebuffer(device, &framebufferInfo, nullptr, &swapChainFramebuffers[i]));
    }
    
    VkCommandPool commandPool;
    VkCommandPoolCreateInfo poolInfo{};
    poolInfo.sType = VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO;
    poolInfo.queueFamilyIndex = graphicsQueueFamilyIndex;
    poolInfo.flags = 0;
    VK_ASSERT(vkCreateCommandPool(device, &poolInfo, nullptr, &commandPool));
    
    std::vector<VkCommandBuffer> commandBuffers;
    commandBuffers.resize(swapChainFramebuffers.size());
    VkCommandBufferAllocateInfo allocInfo{};
    allocInfo.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO;
    allocInfo.commandPool = commandPool;
    allocInfo.level = VK_COMMAND_BUFFER_LEVEL_PRIMARY;
    allocInfo.commandBufferCount = static_cast<uint32_t>(commandBuffers.size());
    VK_ASSERT(vkAllocateCommandBuffers(device, &allocInfo, commandBuffers.data()));
    
    for (size_t i = 0; i < commandBuffers.size(); i++)
    {
        VkCommandBufferBeginInfo beginInfo{};
        beginInfo.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO;
        VK_ASSERT(vkBeginCommandBuffer(commandBuffers[i], &beginInfo));
        
        VkRenderPassBeginInfo renderPassInfo{};
        renderPassInfo.sType = VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO;
        renderPassInfo.renderPass = renderPass;
        renderPassInfo.framebuffer = swapChainFramebuffers[i];
        renderPassInfo.renderArea.offset = { 0, 0 };
        renderPassInfo.renderArea.extent = swapChainExtent;
        VkClearValue clearColor = { {{0.0f, 1.0f, 0.0f, 1.0f}} };
        renderPassInfo.clearValueCount = 1;
        renderPassInfo.pClearValues = &clearColor;
        
        vkCmdBeginRenderPass(commandBuffers[i], &renderPassInfo, VK_SUBPASS_CONTENTS_INLINE);
        
        //todo
        
        vkCmdEndRenderPass(commandBuffers[i]);
        
        VK_ASSERT(vkEndCommandBuffer(commandBuffers[i]));
    }
    
    
    std::vector<VkSemaphore> imageAvailableSemaphores;
    std::vector<VkSemaphore> renderFinishedSemaphores;
    std::vector<VkFence> inFlightFences;
    std::vector<VkFence> imagesInFlight;
    
    imageAvailableSemaphores.resize(MAX_CONCURRENT_FRAME_COUNT);
    renderFinishedSemaphores.resize(MAX_CONCURRENT_FRAME_COUNT);
    inFlightFences.resize(MAX_CONCURRENT_FRAME_COUNT);
    imagesInFlight.resize(swapChainImages.size(), VK_NULL_HANDLE);
    
    VkSemaphoreCreateInfo semaphoreInfo{};
    semaphoreInfo.sType = VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO;
    
    VkFenceCreateInfo fenceInfo{};
    fenceInfo.sType = VK_STRUCTURE_TYPE_FENCE_CREATE_INFO;
    fenceInfo.flags = VK_FENCE_CREATE_SIGNALED_BIT;
    
    for (size_t i = 0; i < MAX_CONCURRENT_FRAME_COUNT; i++) {
        
        VK_ASSERT(vkCreateSemaphore(device, &semaphoreInfo, nullptr, &imageAvailableSemaphores[i]));
        VK_ASSERT(vkCreateSemaphore(device, &semaphoreInfo, nullptr, &renderFinishedSemaphores[i]));
        VK_ASSERT(vkCreateFence(device, &fenceInfo, nullptr, &inFlightFences[i]));
    }
    
    
    
    bool quit = false;
    size_t currentFrame = 0;
    bool isWindowResized = false;
    while (!quit)
    {
        // poll events
        SDL_Event events;
        while (SDL_PollEvent(&events))
        {
            switch (events.type)
            {
                case SDL_QUIT:
                    quit = true;
                    break;
                case SDL_WINDOWEVENT:
                {
                    if (events.window.event == SDL_WINDOWEVENT_SIZE_CHANGED || events.window.event == SDL_WINDOWEVENT_RESIZED)
                    {
                        isWindowResized = true;
                    }
                    break;
                }
                default:
                    break;
            }
        }
        
        VK_ASSERT(vkWaitForFences(device, 1, &inFlightFences[currentFrame], VK_TRUE, UINT64_MAX));
        
        uint32_t imageIndex;
        VkResult result = vkAcquireNextImageKHR(device, swapChain, UINT64_MAX, imageAvailableSemaphores[currentFrame], VK_NULL_HANDLE, &imageIndex);
        
        if (result == VK_ERROR_OUT_OF_DATE_KHR || result == VK_SUBOPTIMAL_KHR)
        {
            // recreate swapchain
            {
                SDL_Vulkan_GetDrawableSize(window, &width, &height);
                while (width == 0 || height == 0) {
                    SDL_Vulkan_GetDrawableSize(window, &width, &height);
                    SDL_WaitEvent(&events);
                }
                
                vkDeviceWaitIdle(device);
                
                // destroy old swapchain
                {
                    for (size_t i = 0; i < swapChainFramebuffers.size(); i++) {
                        vkDestroyFramebuffer(device, swapChainFramebuffers[i], nullptr);
                    }
                    
                    vkFreeCommandBuffers(device, commandPool, static_cast<uint32_t>(commandBuffers.size()), commandBuffers.data());
                    
                    vkDestroyPipelineLayout(device, pipelineLayout, nullptr);
                    vkDestroyRenderPass(device, renderPass, nullptr);
                    
                    for (size_t i = 0; i < swapChainImageViews.size(); i++) {
                        vkDestroyImageView(device, swapChainImageViews[i], nullptr);
                    }
                    
                    vkDestroySwapchainKHR(device, swapChain, nullptr);
                }
                
                // new swapchain
                {
                    swapChainExtent.width = static_cast<uint32_t>(width);
                    swapChainExtent.height = static_cast<uint32_t>(height);
                    
                    swapchainInfo.sType = VK_STRUCTURE_TYPE_SWAPCHAIN_CREATE_INFO_KHR;
                    swapchainInfo.oldSwapchain = VK_NULL_HANDLE;
                    swapchainInfo.surface = surface;
                    swapchainInfo.minImageCount = imageCount;
                    swapchainInfo.imageFormat = VK_FORMAT_B8G8R8A8_SRGB;
                    swapchainInfo.imageColorSpace = VK_COLOR_SPACE_SRGB_NONLINEAR_KHR;
                    swapchainInfo.imageExtent = swapChainExtent;
                    swapchainInfo.imageArrayLayers = 1;
                    swapchainInfo.imageUsage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT;
                    swapchainInfo.presentMode = presentMode;
                    swapchainInfo.compositeAlpha = VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR;
                    swapchainInfo.clipped = VK_TRUE;
                    swapchainInfo.preTransform = surfaceCapabilities.currentTransform;
                    
                    VK_ASSERT(vkCreateSwapchainKHR(device, &swapchainInfo, nullptr, &swapChain));
                    
                    VK_ASSERT(vkGetSwapchainImagesKHR(device, swapChain, &imageCount, nullptr));
                    swapChainImages.resize(imageCount);
                    VK_ASSERT(vkGetSwapchainImagesKHR(device, swapChain, &imageCount, swapChainImages.data()));
                    
                    swapChainImageViews.resize(swapChainImages.size());
                    for (size_t i = 0; i < swapChainImages.size(); i++) {
                        VkImageViewCreateInfo imgViewInfo{};
                        imgViewInfo.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO;
                        imgViewInfo.image = swapChainImages[i];
                        imgViewInfo.viewType = VK_IMAGE_VIEW_TYPE_2D;
                        imgViewInfo.format = VK_FORMAT_B8G8R8A8_SRGB;
                        imgViewInfo.components.r = VK_COMPONENT_SWIZZLE_IDENTITY;
                        imgViewInfo.components.g = VK_COMPONENT_SWIZZLE_IDENTITY;
                        imgViewInfo.components.b = VK_COMPONENT_SWIZZLE_IDENTITY;
                        imgViewInfo.components.a = VK_COMPONENT_SWIZZLE_IDENTITY;
                        imgViewInfo.subresourceRange.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
                        imgViewInfo.subresourceRange.baseMipLevel = 0;
                        imgViewInfo.subresourceRange.levelCount = 1;
                        imgViewInfo.subresourceRange.baseArrayLayer = 0;
                        imgViewInfo.subresourceRange.layerCount = 1;
                        VK_ASSERT(vkCreateImageView(device, &imgViewInfo, nullptr, &swapChainImageViews[i]));
                    }
                    
                    colorAttachment.format = VK_FORMAT_B8G8R8A8_SRGB;
                    colorAttachment.samples = VK_SAMPLE_COUNT_1_BIT;
                    colorAttachment.loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR;
                    colorAttachment.storeOp = VK_ATTACHMENT_STORE_OP_STORE;
                    colorAttachment.stencilLoadOp = VK_ATTACHMENT_LOAD_OP_DONT_CARE;
                    colorAttachment.stencilStoreOp = VK_ATTACHMENT_STORE_OP_DONT_CARE;
                    colorAttachment.initialLayout = VK_IMAGE_LAYOUT_UNDEFINED;
                    colorAttachment.finalLayout = VK_IMAGE_LAYOUT_PRESENT_SRC_KHR;
                    
                    colorAttachmentRef.attachment = 0;
                    colorAttachmentRef.layout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
                    
                    subpass.pipelineBindPoint = VK_PIPELINE_BIND_POINT_GRAPHICS;
                    subpass.colorAttachmentCount = 1;
                    subpass.pColorAttachments = &colorAttachmentRef;
                    
                    renderPassInfo.sType = VK_STRUCTURE_TYPE_RENDER_PASS_CREATE_INFO;
                    renderPassInfo.attachmentCount = 1;
                    renderPassInfo.pAttachments = &colorAttachment;
                    renderPassInfo.subpassCount = 1;
                    renderPassInfo.pSubpasses = &subpass;
                    
                    VK_ASSERT(vkCreateRenderPass(device, &renderPassInfo, nullptr, &renderPass));
                    
                    swapChainFramebuffers.resize(swapChainImageViews.size());
                    for (size_t i = 0; i < swapChainImageViews.size(); i++)
                    {
                        VkImageView attachments[] = {
                            swapChainImageViews[i]
                        };
                        VkFramebufferCreateInfo framebufferInfo{};
                        framebufferInfo.sType = VK_STRUCTURE_TYPE_FRAMEBUFFER_CREATE_INFO;
                        framebufferInfo.renderPass = renderPass;
                        framebufferInfo.attachmentCount = 1;
                        framebufferInfo.pAttachments = attachments;
                        framebufferInfo.width = swapChainExtent.width;
                        framebufferInfo.height = swapChainExtent.height;
                        framebufferInfo.layers = 1;
                        
                        VK_ASSERT(vkCreateFramebuffer(device, &framebufferInfo, nullptr, &swapChainFramebuffers[i]));
                    }
                    
                    commandBuffers.resize(swapChainFramebuffers.size());
                    allocInfo.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO;
                    allocInfo.commandPool = commandPool;
                    allocInfo.level = VK_COMMAND_BUFFER_LEVEL_PRIMARY;
                    allocInfo.commandBufferCount = static_cast<uint32_t>(commandBuffers.size());
                    VK_ASSERT(vkAllocateCommandBuffers(device, &allocInfo, commandBuffers.data()));
                    
                    for (size_t i = 0; i < commandBuffers.size(); i++)
                    {
                        VkCommandBufferBeginInfo beginInfo{};
                        beginInfo.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO;
                        VK_ASSERT(vkBeginCommandBuffer(commandBuffers[i], &beginInfo));
                        
                        VkRenderPassBeginInfo renderPassInfo{};
                        renderPassInfo.sType = VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO;
                        renderPassInfo.renderPass = renderPass;
                        renderPassInfo.framebuffer = swapChainFramebuffers[i];
                        renderPassInfo.renderArea.offset = { 0, 0 };
                        renderPassInfo.renderArea.extent = swapChainExtent;
                        VkClearValue clearColor = { {{0.0f, 1.0f, 0.0f, 1.0f}} };
                        renderPassInfo.clearValueCount = 1;
                        renderPassInfo.pClearValues = &clearColor;
                        
                        vkCmdBeginRenderPass(commandBuffers[i], &renderPassInfo, VK_SUBPASS_CONTENTS_INLINE);
                        
                        //todo
                        
                        vkCmdEndRenderPass(commandBuffers[i]);
                        
                        VK_ASSERT(vkEndCommandBuffer(commandBuffers[i]));
                    }
                }
            }
            continue;
        }
        VK_ASSERT(result);
        
        if (imagesInFlight[imageIndex] != VK_NULL_HANDLE) {
            VK_ASSERT(vkWaitForFences(device, 1, &imagesInFlight[imageIndex], VK_TRUE, UINT64_MAX));
        }
        imagesInFlight[imageIndex] = inFlightFences[currentFrame];
        
        VkSubmitInfo submitInfo{};
        submitInfo.sType = VK_STRUCTURE_TYPE_SUBMIT_INFO;
        
        VkSemaphore waitSemaphores[] = { imageAvailableSemaphores[currentFrame] };
        VkPipelineStageFlags waitStages[] = { VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT };
        submitInfo.waitSemaphoreCount = 1;
        submitInfo.pWaitSemaphores = waitSemaphores;
        submitInfo.pWaitDstStageMask = waitStages;
        
        submitInfo.commandBufferCount = 1;
        submitInfo.pCommandBuffers = &commandBuffers[imageIndex];
        
        VkSemaphore signalSemaphores[] = { renderFinishedSemaphores[currentFrame] };
        submitInfo.signalSemaphoreCount = 1;
        submitInfo.pSignalSemaphores = signalSemaphores;
        
        VK_ASSERT(vkResetFences(device, 1, &inFlightFences[currentFrame]));
        
        VK_ASSERT(vkQueueSubmit(graphicsQueue, 1, &submitInfo, inFlightFences[currentFrame]));
        
        VkPresentInfoKHR presentInfo{};
        presentInfo.sType = VK_STRUCTURE_TYPE_PRESENT_INFO_KHR;
        
        presentInfo.waitSemaphoreCount = 1;
        presentInfo.pWaitSemaphores = signalSemaphores;
        
        VkSwapchainKHR swapChains[] = { swapChain };
        presentInfo.swapchainCount = 1;
        presentInfo.pSwapchains = swapChains;
        
        presentInfo.pImageIndices = &imageIndex;
        
        result = vkQueuePresentKHR(presentQueue, &presentInfo);
        
        if (result == VK_ERROR_OUT_OF_DATE_KHR || result == VK_SUBOPTIMAL_KHR || isWindowResized)
        {
            isWindowResized = false;
            
            // recreate swapchain
            {
                SDL_Vulkan_GetDrawableSize(window, &width, &height);
                while (width == 0 || height == 0) {
                    SDL_Vulkan_GetDrawableSize(window, &width, &height);
                    SDL_WaitEvent(&events);
                }
                
                vkDeviceWaitIdle(device);
                
                // destroy old swapchain
                {
                    for (size_t i = 0; i < swapChainFramebuffers.size(); i++) {
                        vkDestroyFramebuffer(device, swapChainFramebuffers[i], nullptr);
                    }
                    
                    vkFreeCommandBuffers(device, commandPool, static_cast<uint32_t>(commandBuffers.size()), commandBuffers.data());
                    
                    vkDestroyPipelineLayout(device, pipelineLayout, nullptr);
                    vkDestroyRenderPass(device, renderPass, nullptr);
                    
                    for (size_t i = 0; i < swapChainImageViews.size(); i++) {
                        vkDestroyImageView(device, swapChainImageViews[i], nullptr);
                    }
                    
                    vkDestroySwapchainKHR(device, swapChain, nullptr);
                }
                
                // new swapchain
                {
                    swapChainExtent.width = static_cast<uint32_t>(width);
                    swapChainExtent.height = static_cast<uint32_t>(height);
                    
                    swapchainInfo.sType = VK_STRUCTURE_TYPE_SWAPCHAIN_CREATE_INFO_KHR;
                    swapchainInfo.oldSwapchain = VK_NULL_HANDLE;
                    swapchainInfo.surface = surface;
                    swapchainInfo.minImageCount = imageCount;
                    swapchainInfo.imageFormat = VK_FORMAT_B8G8R8A8_SRGB;
                    swapchainInfo.imageColorSpace = VK_COLOR_SPACE_SRGB_NONLINEAR_KHR;
                    swapchainInfo.imageExtent = swapChainExtent;
                    swapchainInfo.imageArrayLayers = 1;
                    swapchainInfo.imageUsage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT;
                    swapchainInfo.presentMode = presentMode;
                    swapchainInfo.compositeAlpha = VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR;
                    swapchainInfo.clipped = VK_TRUE;
                    swapchainInfo.preTransform = surfaceCapabilities.currentTransform;
                    
                    VK_ASSERT(vkCreateSwapchainKHR(device, &swapchainInfo, nullptr, &swapChain));
                    
                    VK_ASSERT(vkGetSwapchainImagesKHR(device, swapChain, &imageCount, nullptr));
                    swapChainImages.resize(imageCount);
                    VK_ASSERT(vkGetSwapchainImagesKHR(device, swapChain, &imageCount, swapChainImages.data()));
                    
                    swapChainImageViews.resize(swapChainImages.size());
                    for (size_t i = 0; i < swapChainImages.size(); i++) {
                        VkImageViewCreateInfo imgViewInfo{};
                        imgViewInfo.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO;
                        imgViewInfo.image = swapChainImages[i];
                        imgViewInfo.viewType = VK_IMAGE_VIEW_TYPE_2D;
                        imgViewInfo.format = VK_FORMAT_B8G8R8A8_SRGB;
                        imgViewInfo.components.r = VK_COMPONENT_SWIZZLE_IDENTITY;
                        imgViewInfo.components.g = VK_COMPONENT_SWIZZLE_IDENTITY;
                        imgViewInfo.components.b = VK_COMPONENT_SWIZZLE_IDENTITY;
                        imgViewInfo.components.a = VK_COMPONENT_SWIZZLE_IDENTITY;
                        imgViewInfo.subresourceRange.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
                        imgViewInfo.subresourceRange.baseMipLevel = 0;
                        imgViewInfo.subresourceRange.levelCount = 1;
                        imgViewInfo.subresourceRange.baseArrayLayer = 0;
                        imgViewInfo.subresourceRange.layerCount = 1;
                        VK_ASSERT(vkCreateImageView(device, &imgViewInfo, nullptr, &swapChainImageViews[i]));
                    }
                    
                    colorAttachment.format = VK_FORMAT_B8G8R8A8_SRGB;
                    colorAttachment.samples = VK_SAMPLE_COUNT_1_BIT;
                    colorAttachment.loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR;
                    colorAttachment.storeOp = VK_ATTACHMENT_STORE_OP_STORE;
                    colorAttachment.stencilLoadOp = VK_ATTACHMENT_LOAD_OP_DONT_CARE;
                    colorAttachment.stencilStoreOp = VK_ATTACHMENT_STORE_OP_DONT_CARE;
                    colorAttachment.initialLayout = VK_IMAGE_LAYOUT_UNDEFINED;
                    colorAttachment.finalLayout = VK_IMAGE_LAYOUT_PRESENT_SRC_KHR;
                    
                    colorAttachmentRef.attachment = 0;
                    colorAttachmentRef.layout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
                    
                    subpass.pipelineBindPoint = VK_PIPELINE_BIND_POINT_GRAPHICS;
                    subpass.colorAttachmentCount = 1;
                    subpass.pColorAttachments = &colorAttachmentRef;
                    
                    renderPassInfo.sType = VK_STRUCTURE_TYPE_RENDER_PASS_CREATE_INFO;
                    renderPassInfo.attachmentCount = 1;
                    renderPassInfo.pAttachments = &colorAttachment;
                    renderPassInfo.subpassCount = 1;
                    renderPassInfo.pSubpasses = &subpass;
                    
                    VK_ASSERT(vkCreateRenderPass(device, &renderPassInfo, nullptr, &renderPass));
                    
                    swapChainFramebuffers.resize(swapChainImageViews.size());
                    for (size_t i = 0; i < swapChainImageViews.size(); i++)
                    {
                        VkImageView attachments[] = {
                            swapChainImageViews[i]
                        };
                        VkFramebufferCreateInfo framebufferInfo{};
                        framebufferInfo.sType = VK_STRUCTURE_TYPE_FRAMEBUFFER_CREATE_INFO;
                        framebufferInfo.renderPass = renderPass;
                        framebufferInfo.attachmentCount = 1;
                        framebufferInfo.pAttachments = attachments;
                        framebufferInfo.width = swapChainExtent.width;
                        framebufferInfo.height = swapChainExtent.height;
                        framebufferInfo.layers = 1;
                        
                        VK_ASSERT(vkCreateFramebuffer(device, &framebufferInfo, nullptr, &swapChainFramebuffers[i]));
                    }
                    
                    commandBuffers.resize(swapChainFramebuffers.size());
                    allocInfo.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO;
                    allocInfo.commandPool = commandPool;
                    allocInfo.level = VK_COMMAND_BUFFER_LEVEL_PRIMARY;
                    allocInfo.commandBufferCount = static_cast<uint32_t>(commandBuffers.size());
                    VK_ASSERT(vkAllocateCommandBuffers(device, &allocInfo, commandBuffers.data()));
                    
                    for (size_t i = 0; i < commandBuffers.size(); i++)
                    {
                        VkCommandBufferBeginInfo beginInfo{};
                        beginInfo.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO;
                        VK_ASSERT(vkBeginCommandBuffer(commandBuffers[i], &beginInfo));
                        
                        VkRenderPassBeginInfo renderPassInfo{};
                        renderPassInfo.sType = VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO;
                        renderPassInfo.renderPass = renderPass;
                        renderPassInfo.framebuffer = swapChainFramebuffers[i];
                        renderPassInfo.renderArea.offset = { 0, 0 };
                        renderPassInfo.renderArea.extent = swapChainExtent;
                        VkClearValue clearColor = { {{0.0f, 1.0f, 0.0f, 1.0f}} };
                        renderPassInfo.clearValueCount = 1;
                        renderPassInfo.pClearValues = &clearColor;
                        
                        vkCmdBeginRenderPass(commandBuffers[i], &renderPassInfo, VK_SUBPASS_CONTENTS_INLINE);
                        
                        //todo
                        
                        vkCmdEndRenderPass(commandBuffers[i]);
                        
                        VK_ASSERT(vkEndCommandBuffer(commandBuffers[i]));
                    }
                }
            }
        }
        
        currentFrame = (currentFrame + 1) % MAX_CONCURRENT_FRAME_COUNT;
        
    }
    
    
    
    
    vkDeviceWaitIdle(device);
    
    
    for (size_t i = 0; i < MAX_CONCURRENT_FRAME_COUNT; i++) {
        vkDestroySemaphore(device, renderFinishedSemaphores[i], nullptr);
        vkDestroySemaphore(device, imageAvailableSemaphores[i], nullptr);
        vkDestroyFence(device, inFlightFences[i], nullptr);
    }
    
    // destroy old swapchain
    {
        for (size_t i = 0; i < swapChainFramebuffers.size(); i++) {
            vkDestroyFramebuffer(device, swapChainFramebuffers[i], nullptr);
        }
        
        vkFreeCommandBuffers(device, commandPool, static_cast<uint32_t>(commandBuffers.size()), commandBuffers.data());
        
        vkDestroyPipelineLayout(device, pipelineLayout, nullptr);
        vkDestroyRenderPass(device, renderPass, nullptr);
        
        for (size_t i = 0; i < swapChainImageViews.size(); i++) {
            vkDestroyImageView(device, swapChainImageViews[i], nullptr);
        }
        
        vkDestroySwapchainKHR(device, swapChain, nullptr);
    }
    
    vkDestroyCommandPool(device, commandPool, nullptr);
    
    vkDestroySurfaceKHR(instance, surface, nullptr);
    
    vkDestroyDevice(device, nullptr);
    
    vkDestroyInstance(instance, nullptr);
    
    SDL_DestroyWindow(window);
    SDL_Quit();
    
    return 0;
    
}
#endif