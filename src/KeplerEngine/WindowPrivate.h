//
// Created by Mickael Bonfill on 2020-10-12.
//

#pragma once

#include <KeplerEngine/Window.h>

#include <KeplerEngine/VulkanInstance.h>
#include <SDL2/SDL.h>

#include <map>

struct SDL_Window;

namespace KeplerEngine
{
	class VulkanInstance;

	class WindowPrivate
	{
	public:
		explicit WindowPrivate(Window *window);
		WindowPrivate(const WindowPrivate & s) = default;
		WindowPrivate(WindowPrivate && s) = default;
		WindowPrivate& operator=(const WindowPrivate & s) = default;
		WindowPrivate& operator=(WindowPrivate && s) = default;
		~WindowPrivate();

		bool beginFrame();
		bool checkDeviceLost(VkResult err);
		void destroy() noexcept;
		bool endFrame();
		void ensureStarted();
		void init();
		void processEvent(const SDL_Event* event);
		void recreateSwapChain() noexcept;
		void releaseSwapChain() noexcept;
		void reset() noexcept;
		void setVisible(bool visible) noexcept;
		void tryQuit() noexcept;
		bool update();
		

		int currentConcurrentFrame = 0;
		Window* q = nullptr;

		SDL_Window* sdlWindow = nullptr;
		uint32_t wId = 0;

		bool visible = false;

		VkCommandPool cmdPool = VK_NULL_HANDLE;
		std::vector<VkCommandBuffer> commandBuffers;
		VkDevice dev = VK_NULL_HANDLE;
		VolkDeviceTable* devFuncs = nullptr;
		VkQueue gfxQueue = VK_NULL_HANDLE;
		uint32_t gfxQueueFamilyIdx = -1;
		std::vector<VkSemaphore> imageAvailableSemaphores;
		uint32_t imageIndex = 0;
		std::vector<VkFence> imagesInFlight;
		std::vector<VkFence> inFlightFences;
		VkRenderPass mainRenderPass = VK_NULL_HANDLE;
		int physDevIndex = 0;
		std::vector<VkPhysicalDevice> physDevs;
		std::vector<VkPhysicalDeviceProperties> physDevProps;
		VkCommandPool presCmdPool = VK_NULL_HANDLE;
		VkQueue presQueue = VK_NULL_HANDLE;
		uint32_t presQueueFamilyIdx = -1;
		VulkanRenderer* renderer = nullptr;
		std::vector<VkSemaphore> renderFinishedSemaphores;
		std::map<VkPhysicalDevice, std::vector<VkExtensionProperties> > supportedDevExtensions;
		VkSurfaceKHR surface = VK_NULL_HANDLE;
		VkSwapchainKHR swapChain = VK_NULL_HANDLE;
		VulkanInstance* inst = nullptr;

		enum Status {
			StatusUninitialized,
			StatusFail,
			StatusFailRetry,
			StatusDeviceReady,
			StatusReady
		};
		Status status = StatusUninitialized;
	};
}