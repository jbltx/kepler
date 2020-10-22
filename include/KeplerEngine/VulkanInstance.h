//
// Created by Mickael Bonfill on 2020-10-19.
//

#pragma once

#include "KeplerEngine_export.h"

#include <volk.h>

#include <vector>

namespace KeplerEngine
{
    class Window;

    struct VersionNumber
    {
        VersionNumber(uint32_t major, uint32_t minor, uint32_t patch);
        uint32_t major;
        uint32_t minor;
        uint32_t patch;
    };

    class KEPLER_ENGINE_EXPORT VulkanInstance
    {
    public:
        explicit VulkanInstance();
        ~VulkanInstance();

        VersionNumber apiVersion() const;
        bool create();
        void destroy();
        std::vector<const char*> extensions() const;
        bool isValid() const;
        std::vector<const char*> layers() const;
        void resetDeviceFunctions(VkDevice device);

        void setApiVersion(const VersionNumber &version);
        void setExtensions(const std::vector<const char*> &extensions);
        void setLayers(const std::vector<const char*> &layers);

        std::vector<VkExtensionProperties> supportedExtensions();
        std::vector<VkLayerProperties> supportedLayers();

        static VkSurfaceKHR surfaceForWindow(Window* window);

        VkInstance vkInstance();

    private:
        bool areExtensionsAvailable();
        bool areLayersAvailable();
        bool createDebugReport();

        VersionNumber m_apiVersion;
        VkDebugReportCallbackEXT m_debugReportCallbackExt;
        std::vector<const char*> m_extensions;
        std::vector<const char*> m_layers;
        std::vector<VkExtensionProperties> m_supportedExtensions;
        std::vector<VkLayerProperties> m_supportedLayers;
        VkInstance m_vkInstance;
    };
}