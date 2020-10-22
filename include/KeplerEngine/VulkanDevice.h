#pragma once

#include "KeplerEngine_export.h"

#include "VulkanInstance.h"

namespace KeplerEngine
{
	class KEPLER_ENGINE_EXPORT VulkanDevice
	{
	public:
		explicit VulkanDevice(VulkanInstance* instance);
		~VulkanDevice();

		bool areExtensionsAvailable();
		bool create();
		VkDevice device() const;
		VolkDeviceTable funcs() const;
		bool hasValidVulkanFunctions() const;
		void reset();
		void setExtensions(const std::vector<const char*> &extensions);
		void setPhysicalDeviceIndex(int index);
		void setReferenceSurface(VkSurfaceKHR surface);
		std::vector<VkExtensionProperties> supportedExtensions(const char* pLayerName);
		std::vector<VkPhysicalDevice> supportedPhysicalDevices();
		

	private:
		VkDevice m_device;
		std::vector<const char*> m_extensions;
		VkQueue m_gfxQueue;
		uint32_t m_gfxQueueFamilyIdx;
		int m_physicalDeviceIndex;
		std::vector<VkPhysicalDevice> m_physicalDevices;
		VkQueue m_presQueue;
		uint32_t m_presQueueFamilyIdx;
		VkSurfaceKHR m_referenceSurface;
		std::vector<VkExtensionProperties> m_supportedExtensions;
		VolkDeviceTable m_table;
		VulkanInstance* m_vulkanInstance;
	};
}