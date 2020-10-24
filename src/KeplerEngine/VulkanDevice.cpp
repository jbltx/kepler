#include <KeplerEngine/VulkanDevice.h>

#include <KeplerEngine/Logger.h>

#include <cassert>

using namespace KeplerEngine;

///////////////////////////////////////////////////////////////////////////////

VulkanDevice::VulkanDevice(VulkanInstance* instance)
	: m_device(VK_NULL_HANDLE)
	, m_extensions({})
	, m_gfxQueue(VK_NULL_HANDLE)
	, m_gfxQueueFamilyIdx(-1)
	, m_physicalDeviceIndex(-1)
	, m_physicalDevices({})
	, m_presQueue(VK_NULL_HANDLE)
	, m_presQueueFamilyIdx(-1)
	, m_referenceSurface(VK_NULL_HANDLE)
	, m_supportedExtensions({})
	, m_table(nullptr)
	, m_vulkanInstance(instance)
{
	
}

///////////////////////////////////////////////////////////////////////////////

VulkanDevice::~VulkanDevice()
{
	reset();
}

///////////////////////////////////////////////////////////////////////////////

bool VulkanDevice::areExtensionsAvailable()
{
	std::vector<VkExtensionProperties> props = supportedExtensions(nullptr);

	for (const char* name : m_extensions)
	{
		bool found = false;
		for (const auto& prop : props)
		{
			if (strcmp(name, prop.extensionName) == 0)
			{
				found = true;
				break;
			}
		}

		if (!found)
		{
			LogErrorFormat(LOG_CAT_VIDEO,
				"[VulkanDevice] Unable to find extension %s", name);
			return false;
		}
	}
	return true;
}

///////////////////////////////////////////////////////////////////////////////

bool VulkanDevice::create()
{
	reset();

	supportedPhysicalDevices();

	if (m_physicalDevices.empty())
	{
		if (m_physicalDeviceIndex < 0)
		{
			LogError(LOG_CAT_VIDEO,
				"[VulkanDevice] None physical device found");
		}
		else
		{
			LogError(LOG_CAT_VIDEO,
				"[VulkanDevice] Setting a physical device index but none physical device was found");
		}
		return false;
	}

	if (m_physicalDeviceIndex < 0 || m_physicalDeviceIndex >= m_physicalDevices.size())
	{
		LogError(LOG_CAT_VIDEO,
			"[VulkanDevice] Invalid chosen physical device index");
		return false;
	}

	VkPhysicalDevice physicalDevice = m_physicalDevices.at(m_physicalDeviceIndex);

	if (physicalDevice == VK_NULL_HANDLE)
	{
		LogError(LOG_CAT_VIDEO,
			"[VulkanDevice] Some extensions are missing, aborting logical device creation");
		return false;
	}

	if (!areExtensionsAvailable())
	{
		LogError(LOG_CAT_VIDEO,
			"[VulkanDevice] Some extensions are missing, aborting logical device creation");
		return false;
	}

	VkPhysicalDeviceFeatures features = {};
	vkGetPhysicalDeviceFeatures(physicalDevice, &features); // all available features will be enabled

	uint32_t queueFamilyCount = 0;
	vkGetPhysicalDeviceQueueFamilyProperties(physicalDevice, &queueFamilyCount, nullptr);
	std::vector<VkQueueFamilyProperties> queueFamilyProps(queueFamilyCount);
	vkGetPhysicalDeviceQueueFamilyProperties(physicalDevice, &queueFamilyCount, queueFamilyProps.data());
	m_gfxQueueFamilyIdx = static_cast<uint32_t>(-1);
	m_presQueueFamilyIdx = static_cast<uint32_t>(-1);
	for (int i = 0; i < queueFamilyProps.size(); ++i) 
	{
		VkBool32 supportsPresent = VK_FALSE;
		vkGetPhysicalDeviceSurfaceSupportKHR(physicalDevice, i, m_referenceSurface, &supportsPresent);
		LogInfoFormat(LOG_CAT_VIDEO, "[VulkanDevice] Queue family %d: flags=0x%x count=%d supportsPresent=%d", i,
			queueFamilyProps.at(i).queueFlags, queueFamilyProps.at(i).queueCount, supportsPresent);
		if (m_gfxQueueFamilyIdx == static_cast<uint32_t>(-1)
			&& (queueFamilyProps.at(i).queueFlags & VK_QUEUE_GRAPHICS_BIT)
			&& supportsPresent)
		{
			m_gfxQueueFamilyIdx = i;
			break;
		}
	}
	if (m_gfxQueueFamilyIdx != static_cast<uint32_t>(-1))
	{
		m_presQueueFamilyIdx = m_gfxQueueFamilyIdx;
	}
	else {
		LogInfo(LOG_CAT_VIDEO, "[VulkanDevice] No queue with graphics+present; trying separate queues");
		for (int i = 0; i < queueFamilyProps.size(); ++i) {
			if (m_gfxQueueFamilyIdx == static_cast<uint32_t>(-1) && (queueFamilyProps.at(i).queueFlags & VK_QUEUE_GRAPHICS_BIT))
				m_gfxQueueFamilyIdx = i;
			VkBool32 supportsPresent = VK_FALSE;
			vkGetPhysicalDeviceSurfaceSupportKHR(physicalDevice, i, m_referenceSurface, &supportsPresent);
			if (m_presQueueFamilyIdx == static_cast<uint32_t>(-1) && supportsPresent)
				m_presQueueFamilyIdx = i;
		}
	}
	if (m_gfxQueueFamilyIdx == static_cast<uint32_t>(-1))
	{
		LogWarn(LOG_CAT_VIDEO, "[VulkanDevice] No graphics queue family found");
		return false;
	}
	if (m_presQueueFamilyIdx == static_cast<uint32_t>(-1))
	{
		LogWarn(LOG_CAT_VIDEO, "[VulkanDevice] No present queue family found");
		return false;
	}

	LogInfoFormat(LOG_CAT_VIDEO, "[VulkanDevice] Using queue families: graphics = %u present = %u", m_gfxQueueFamilyIdx, m_presQueueFamilyIdx);

	std::vector<VkDeviceQueueCreateInfo> queueInfos = {};
	constexpr float prio = 0.0;
	VkDeviceQueueCreateInfo queueInfoGfx = {
		VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO,
		nullptr,
		0,
		m_gfxQueueFamilyIdx,
		1,
		&prio
	};
	queueInfos.push_back(queueInfoGfx);
	if (m_gfxQueueFamilyIdx != m_presQueueFamilyIdx) 
	{
		VkDeviceQueueCreateInfo queueInfoPres = {
			VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO,
			nullptr,
			0,
			m_presQueueFamilyIdx,
			1,
			&prio
		};
		queueInfos.push_back(queueInfoPres);
	}

	VkDeviceCreateInfo createInfo = {
		VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO,
		nullptr,
		0,
		static_cast<uint32_t>(queueInfos.size()),
		queueInfos.data(),
		0,
		nullptr,
		static_cast<uint32_t>(m_extensions.size()),
		m_extensions.data(),
		&features
	};

	const VkResult result = vkCreateDevice(physicalDevice, &createInfo, nullptr, &m_device);
	if (result != VK_SUCCESS)
	{
		LogErrorFormat(LOG_CAT_VIDEO,
			"[VulkanDevice] Unable to create logical device (vulkan error code %d)", result);
		return false;
	}

	m_table = new VolkDeviceTable(); //todo(jbltx) Use custom allocator
	volkLoadDeviceTable(m_table, m_device);

	m_table->vkGetDeviceQueue(m_device, m_gfxQueueFamilyIdx, 0, &m_gfxQueue);
	m_table->vkGetDeviceQueue(m_device, m_presQueueFamilyIdx, 0, &m_presQueue);

	return true;
}

///////////////////////////////////////////////////////////////////////////////

VkDevice VulkanDevice::device() const noexcept
{
	return m_device;
}

///////////////////////////////////////////////////////////////////////////////

VolkDeviceTable* VulkanDevice::funcs() const noexcept
{
	return m_table; 
}

///////////////////////////////////////////////////////////////////////////////

bool VulkanDevice::hasValidVulkanFunctions() const noexcept
{
	return (m_table != nullptr);
}

///////////////////////////////////////////////////////////////////////////////

void VulkanDevice::reset() noexcept
{
	//todo(jbltx) reset every resources
	if (hasValidVulkanFunctions())
	{
		if (m_device)
			m_table->vkDestroyDevice(m_device, nullptr);
		m_device = VK_NULL_HANDLE;
		delete m_table;
		m_table = nullptr;
	}
}

void VulkanDevice::setExtensions(const std::vector<const char*>& extensions)
{
	m_extensions = extensions;
}

///////////////////////////////////////////////////////////////////////////////

void VulkanDevice::setPhysicalDeviceIndex(int index) noexcept
{ 
	if (index < 0 || index >= m_physicalDevices.size())
	{
		LogWarnFormat(LOG_CAT_VIDEO, 
			"[VulkanDevice] Please choose a valid physical index, given one is out of bounds : %d/%d", 
			index, m_physicalDevices.size());
	}
	else
	{
		m_physicalDeviceIndex = index;
	}
}

///////////////////////////////////////////////////////////////////////////////

void VulkanDevice::setReferenceSurface(VkSurfaceKHR surface) noexcept
{
	m_referenceSurface = surface;
}

///////////////////////////////////////////////////////////////////////////////

std::vector<VkExtensionProperties> VulkanDevice::supportedExtensions(const char * pLayerName)
{
	assert(m_physicalDeviceIndex > -1);
	if (m_supportedExtensions.empty())
	{
		uint32_t count = 0;
		vkEnumerateDeviceExtensionProperties(m_physicalDevices.at(m_physicalDeviceIndex), pLayerName, &count, nullptr);
		m_supportedExtensions.resize(count);
		vkEnumerateDeviceExtensionProperties(m_physicalDevices.at(m_physicalDeviceIndex), pLayerName, &count, m_supportedExtensions.data());
	}
	return m_supportedExtensions;
}

///////////////////////////////////////////////////////////////////////////////

std::vector<VkPhysicalDevice> VulkanDevice::supportedPhysicalDevices()
{
	if (m_physicalDevices.empty())
	{
		uint32_t count = 0;
		vkEnumeratePhysicalDevices(m_vulkanInstance->vkInstance(), &count, nullptr);
		m_physicalDevices.resize(count);
		vkEnumeratePhysicalDevices(m_vulkanInstance->vkInstance(), &count, m_physicalDevices.data());
	}
	return m_physicalDevices;
}


