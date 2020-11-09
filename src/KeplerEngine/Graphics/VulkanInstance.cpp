#ifndef VMA_IMPLEMENTATION
#define VMA_IMPLEMENTATION 1
#endif // !VMA_IMPLEMENTATION

#include <KeplerEngine/Graphics/VulkanInstance.h>

#include <KeplerEngine/Graphics/Window.h>
#include <KeplerEngine/Core/Logger.h>
#include <KeplerEngine/Core/Application.h>
#include "WindowPrivate.h"

#include <SDL2/SDL_vulkan.h>

using namespace KeplerEngine;

///////////////////////////////////////////////////////////////////////////////

static VkBool32 VKAPI_PTR debugOutputFunction(
    VkDebugReportFlagsEXT                       flags,
    VkDebugReportObjectTypeEXT                  objectType,
    uint64_t                                    object,
    size_t                                      location,
    int32_t                                     messageCode,
    const char*                                 pLayerPrefix,
    const char*                                 pMessage,
    void*                                       pUserData) noexcept
{
    if (flags & VK_DEBUG_REPORT_INFORMATION_BIT_EXT)
    {
        Logger::info(LOG_CAT_VIDEO, "[%s] %s\n", pLayerPrefix, pMessage);
    }
    if (flags & VK_DEBUG_REPORT_DEBUG_BIT_EXT)
    {
        Logger::debug(LOG_CAT_VIDEO, "[%s] %s\n", pLayerPrefix, pMessage);
    }
    if (flags & VK_DEBUG_REPORT_WARNING_BIT_EXT)
    {
        Logger::warn(LOG_CAT_VIDEO, "[%s] %s\n", pLayerPrefix, pMessage);
    }
    if (flags & VK_DEBUG_REPORT_PERFORMANCE_WARNING_BIT_EXT)
    {
        Logger::warn(LOG_CAT_VIDEO, "[%s] %s\n", pLayerPrefix, pMessage);
    }
    if (flags & VK_DEBUG_REPORT_ERROR_BIT_EXT)
    {
        Logger::error(LOG_CAT_VIDEO, "[%s] %s\n", pLayerPrefix, pMessage);
    }
    return VK_FALSE; // always return false, true is for Layer development
}

///////////////////////////////////////////////////////////////////////////////

VersionNumber::VersionNumber(uint32_t major, uint32_t minor, uint32_t patch) noexcept
    : major(major)
    , minor(minor)
    , patch(patch)
{

}

///////////////////////////////////////////////////////////////////////////////

VulkanInstance::VulkanInstance() noexcept
    : m_apiVersion(VersionNumber(1, 0, 0))
    , m_debugReportCallbackExt(VK_NULL_HANDLE)
    , m_vkInstance(VK_NULL_HANDLE)
{ 
    const VkResult result = volkInitialize();
    if (result != VK_SUCCESS)
    {
        LogError(LOG_CAT_VIDEO, "Unable to load Vulkan library");
        return;
    }
}

///////////////////////////////////////////////////////////////////////////////

VulkanInstance::~VulkanInstance()
{ 

}

///////////////////////////////////////////////////////////////////////////////

VersionNumber VulkanInstance::apiVersion() const noexcept
{
    return m_apiVersion;
}

///////////////////////////////////////////////////////////////////////////////

bool VulkanInstance::create()
{
    if (!areLayersAvailable())
        return false;

    if (!areExtensionsAvailable())
        return false;

    VkApplicationInfo appInfo = {
        VK_STRUCTURE_TYPE_APPLICATION_INFO,
        nullptr,
        kApp->name(),
        kApp->version(),
        "Kepler",
        VK_MAKE_VERSION(1, 0, 0),
        VK_MAKE_VERSION(m_apiVersion.major, m_apiVersion.minor, m_apiVersion.patch)
    };

    VkInstanceCreateInfo instanceInfo = {
        VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO,
        nullptr,
        0,
        &appInfo,
        static_cast<uint32_t>(m_layers.size()),
        m_layers.data(),
        static_cast<uint32_t>(m_extensions.size()),
        m_extensions.data() 
    };

    const VkResult result = vkCreateInstance(&instanceInfo, nullptr, &m_vkInstance);
    if (result != VK_SUCCESS)
    {
        LogError(LOG_CAT_VIDEO, "Unable to create Vulkan instance");
        return false;
    }

    volkLoadInstance(m_vkInstance);

#ifndef NDEBUG
    if (!createDebugReport())
        return false;
#endif

    return true;
}

///////////////////////////////////////////////////////////////////////////////

void VulkanInstance::destroy() noexcept
{
    if (m_debugReportCallbackExt != VK_NULL_HANDLE)
        vkDestroyDebugReportCallbackEXT(m_vkInstance, m_debugReportCallbackExt, nullptr);
    if (m_vkInstance != VK_NULL_HANDLE)
        vkDestroyInstance(m_vkInstance, nullptr);
}

///////////////////////////////////////////////////////////////////////////////

VolkDeviceTable* VulkanInstance::deviceFunctions(VkDevice device) const
{
    VolkDeviceTable* table = new VolkDeviceTable(); //todo(jbltx) custom allocator
    volkLoadDeviceTable(table, device);
    return table;
}

///////////////////////////////////////////////////////////////////////////////

std::vector<const char *> VulkanInstance::extensions() const
{
    return m_extensions;
}

///////////////////////////////////////////////////////////////////////////////

bool VulkanInstance::isValid() const noexcept
{
    return m_vkInstance != VK_NULL_HANDLE;
}

///////////////////////////////////////////////////////////////////////////////

std::vector<const char *> VulkanInstance::layers() const
{
    return m_layers;
}

///////////////////////////////////////////////////////////////////////////////

void VulkanInstance::setApiVersion(const VersionNumber &version) noexcept
{
    m_apiVersion = version;
}

///////////////////////////////////////////////////////////////////////////////

void VulkanInstance::setExtensions(const std::vector<const char *> &extensions)
{
    m_extensions = extensions;
}

///////////////////////////////////////////////////////////////////////////////

void VulkanInstance::setLayers(const std::vector<const char *> &layers)
{
    m_layers = layers;
}

///////////////////////////////////////////////////////////////////////////////

std::vector<VkExtensionProperties> VulkanInstance::supportedExtensions()
{
    if (m_supportedExtensions.empty())
    {
        uint32_t extCount = 0;
        vkEnumerateInstanceExtensionProperties(nullptr, &extCount, nullptr);
        m_supportedExtensions.resize(extCount);
        vkEnumerateInstanceExtensionProperties(nullptr, &extCount, m_supportedExtensions.data());
    }
    return m_supportedExtensions;
}

///////////////////////////////////////////////////////////////////////////////

std::vector<VkLayerProperties> VulkanInstance::supportedLayers()
{
    if (m_supportedLayers.empty())
    {
        uint32_t layerCount = 0;
        vkEnumerateInstanceLayerProperties(&layerCount, nullptr);
        m_supportedLayers.resize(layerCount);
        vkEnumerateInstanceLayerProperties(&layerCount, m_supportedLayers.data());
    }
    return m_supportedLayers;
}

///////////////////////////////////////////////////////////////////////////////

bool VulkanInstance::supportsPresent(VkPhysicalDevice physDev, 
    uint32_t queueFamilyIndex, Window* window) const
{
    VkBool32 supported = VK_FALSE;
    vkGetPhysicalDeviceSurfaceSupportKHR(
        physDev, queueFamilyIndex, window->d->surface, &supported);
    return supported == VK_TRUE;
}

///////////////////////////////////////////////////////////////////////////////

VkSurfaceKHR VulkanInstance::surfaceForWindow(const Window *window) noexcept
{
    VkSurfaceKHR surface = VK_NULL_HANDLE;
     
    if (window)
    {
        SDL_Window* sdlWindow = SDL_GetWindowFromID(window->wId());
        if (sdlWindow)
        {
            const SDL_bool result = SDL_Vulkan_CreateSurface(
                sdlWindow,
                window->inst()->vkInstance(), &surface);

            if (result != SDL_TRUE)
                surface = VK_NULL_HANDLE;
        }
    }

    return surface;
}

///////////////////////////////////////////////////////////////////////////////

VkInstance VulkanInstance::vkInstance() noexcept
{
    return m_vkInstance;
}

///////////////////////////////////////////////////////////////////////////////

bool VulkanInstance::areExtensionsAvailable()
{
    std::vector<VkExtensionProperties> props = supportedExtensions();
    for (const char *name : m_extensions) {
        bool found = false;
        for (const auto &prop : props)
        {
            if (strcmp(prop.extensionName, name) == 0)
            {
                found = true;
                break;
            }
        }
        if (!found)
        {
            LogErrorFormat(LOG_CAT_VIDEO,
                           "[VulkanInstance] Unable to find extension %s", name);
            return false;
        }
    }
    return true;
}

///////////////////////////////////////////////////////////////////////////////

bool VulkanInstance::areLayersAvailable()
{
    std::vector<VkLayerProperties> props = supportedLayers();
    for (const char *name : m_layers) {
        bool found = false;
        for (const auto &prop : props)
        {
            if (strcmp(prop.layerName, name) == 0)
            {
                found = true;
                break;
            }
        }
        if (!found)
        {
            LogErrorFormat(LOG_CAT_VIDEO,
                           "[VulkanInstance] Unable to find layer %s", name);
            return false;
        }
    }
    return true;
}

///////////////////////////////////////////////////////////////////////////////

bool VulkanInstance::createDebugReport() noexcept
{ 
    VkDebugReportCallbackCreateInfoEXT createInfo = {
        VK_STRUCTURE_TYPE_DEBUG_REPORT_CALLBACK_CREATE_INFO_EXT,
        nullptr,
        VK_DEBUG_REPORT_WARNING_BIT_EXT |
            VK_DEBUG_REPORT_PERFORMANCE_WARNING_BIT_EXT |
            VK_DEBUG_REPORT_ERROR_BIT_EXT |
            VK_DEBUG_REPORT_INFORMATION_BIT_EXT |
            VK_DEBUG_REPORT_DEBUG_BIT_EXT,
        debugOutputFunction,
        nullptr
    };

    const VkResult result = vkCreateDebugReportCallbackEXT(m_vkInstance, &createInfo, nullptr, &m_debugReportCallbackExt);
    if (result != VK_SUCCESS)
    {
        LogError(LOG_CAT_VIDEO, "Unable to create Vulkan debug report");
        return false;
    }
    return true;
}