//
// Created by Mickael Bonfill on 2020-10-12.
//

#include <KeplerEngine/Renderer.h>
#include <vector>
#include <set>
#include <KeplerEngine/Application.h>
#include <KeplerEngine/Logger.h>

using namespace KeplerEngine;

VkInstance Renderer::s_vkInstance = VK_NULL_HANDLE;

Renderer::Renderer(Window* window)
    : m_window(window)
{
    if (s_vkInstance == VK_NULL_HANDLE)
    {
        createVulkanInstance();
    }
}

void Renderer::createVulkanInstance()
{
    std::vector<const char*> requiredLayerNames {
#if __ANDROID__
        "VK_LAYER_LUNARG_core_validation",
        "VK_LAYER_LUNARG_parameter_validation"
#else
#endif
    };
    std::vector<const char*> requiredExtNames {
        VK_EXT_DEBUG_REPORT_EXTENSION_NAME,
    };

    Application *app = Application::instance();

    uint32_t availableLayerCount = 0;
    std::vector<VkLayerProperties> availableLayerProps;
    vkEnumerateInstanceLayerProperties(&availableLayerCount, nullptr);
    availableLayerProps.resize(availableLayerCount);
    vkEnumerateInstanceLayerProperties(&availableLayerCount, availableLayerProps.data());
    for (const auto &name : requiredLayerNames) {
        bool found = false;
        for (const auto &prop : availableLayerProps)
        {
            if (strcmp(prop.layerName, name) == 0)
            {
                found = true;
                break;
            }
        }
        if (!found)
        {
            LOG_CRITICAL(Logger::Category::VIDEO, "Vulkan Instance : Unable to find layer %s", name);
            return;
        }
    }

    std::vector<const char*> platformExtNames = m_window->vkExtNames();
    requiredExtNames.insert(requiredExtNames.end(), platformExtNames.begin(), platformExtNames.end());

    uint32_t availableExtCount = 0;
    std::vector<VkExtensionProperties> availableExtProps;
    vkEnumerateInstanceExtensionProperties(nullptr, &availableExtCount, nullptr);
    availableExtProps.resize(availableExtCount);
    vkEnumerateInstanceExtensionProperties(nullptr, &availableExtCount, availableExtProps.data());
    for (const auto &name : requiredExtNames) {
        bool found = false;
        for (const auto &prop : availableExtProps)
        {
            if (strcmp(prop.extensionName, name) == 0)
            {
                found = true;
                break;
            }
        }
        if (!found)
        {
            LOG_CRITICAL(Logger::Category::VIDEO, "Vulkan Instance : Unable to find extension %s", name);
            return;
        }
    }

    VkApplicationInfo appInfo{};
    appInfo.sType = VK_STRUCTURE_TYPE_APPLICATION_INFO;
    appInfo.apiVersion = VK_API_VERSION_1_0;
    appInfo.pApplicationName = app->name();
    appInfo.applicationVersion = app->version();

    VkInstanceCreateInfo instanceInfo{};
    instanceInfo.sType = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO;
    instanceInfo.pApplicationInfo = &appInfo;
    instanceInfo.enabledLayerCount = static_cast<uint32_t>(requiredLayerNames.size());
    instanceInfo.enabledExtensionCount = static_cast<uint32_t>(requiredExtNames.size());
    instanceInfo.ppEnabledLayerNames = requiredLayerNames.data();
    instanceInfo.ppEnabledExtensionNames = requiredExtNames.data();

    vkCreateInstance(&instanceInfo, nullptr, &Renderer::s_vkInstance);

    volkLoadInstance(Renderer::s_vkInstance);
}
Renderer::~Renderer()
{
    //todo(jbltx) Check if this is the last renderer
    vkDestroyInstance(Renderer::s_vkInstance, nullptr);
}
