#pragma once

#include "../KeplerEngine_export.h"

#ifndef _countof
#define _countof(array) (sizeof(array) / sizeof(array[0]))
#endif

#include <cfloat>

#include <volk.h>
#define VMA_VULKAN_VERSION 1000000
#define VMA_STATIC_VULKAN_FUNCTIONS 0
#include <vk_mem_alloc.h>
#include <vector>

namespace KeplerEngine
{
    class Window;

    struct VersionNumber
    {
        VersionNumber(uint32_t major, uint32_t minor, uint32_t patch) noexcept;
        uint32_t major;
        uint32_t minor;
        uint32_t patch;
    };

    class KEPLER_ENGINE_EXPORT VulkanInstance
    {
    public:
        explicit VulkanInstance() noexcept;
        VulkanInstance(const VulkanInstance & s) = default;
        VulkanInstance(VulkanInstance && s) = default;
        VulkanInstance& operator=(const VulkanInstance & s) = default;
        VulkanInstance& operator=(VulkanInstance && s) = default;
        ~VulkanInstance();

        VersionNumber apiVersion() const noexcept;
        bool create();
        void destroy() noexcept;
        VolkDeviceTable* deviceFunctions(VkDevice device) const;
        std::vector<const char*> extensions() const;
        bool isValid() const noexcept;
        std::vector<const char*> layers() const;

        void setApiVersion(const VersionNumber &version) noexcept;
        void setExtensions(const std::vector<const char*> &extensions);
        void setLayers(const std::vector<const char*> &layers);

        std::vector<VkExtensionProperties> supportedExtensions();
        std::vector<VkLayerProperties> supportedLayers();
        bool supportsPresent(VkPhysicalDevice physDev, 
            uint32_t queueFamilyIndex, Window* window) const;

        static VkSurfaceKHR surfaceForWindow(const Window* window) noexcept;

        VkInstance vkInstance() noexcept;

    private:
        bool areExtensionsAvailable();
        bool areLayersAvailable();
        bool createDebugReport() noexcept;

        VersionNumber m_apiVersion;
        VkDebugReportCallbackEXT m_debugReportCallbackExt;
        std::vector<const char*> m_extensions;
        std::vector<const char*> m_layers;
        std::vector<VkExtensionProperties> m_supportedExtensions;
        std::vector<VkLayerProperties> m_supportedLayers;
        VkInstance m_vkInstance;
    };
}