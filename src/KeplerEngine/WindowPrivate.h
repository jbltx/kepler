//
// Created by Mickael Bonfill on 2020-10-12.
//

#pragma once

#include <KeplerEngine/Window.h>

#include <KeplerEngine/VulkanInstance.h>
#include <SDL2/SDL.h>

struct SDL_Window;

namespace KeplerEngine
{
	class VulkanDevice;
	class VulkanInstance;

	class WindowPrivate
	{
	public:
		explicit WindowPrivate(Window *window);
		~WindowPrivate();

		void destroy();
		void ensureStarted();
		void init();
		void processEvent(SDL_Event* event);
		void recreateSwapChain();
		void releaseSwapChain();
		void setVisible(bool visible);

		Window* q = nullptr;

		SDL_Window* sdlWindow = nullptr;
		uint32_t wId = 0;

		bool visible = false;

		VkCommandPool cmdPool = VK_NULL_HANDLE;
		VkDevice dev = VK_NULL_HANDLE;
		VkRenderPass mainRenderPass = VK_NULL_HANDLE;
		VkCommandPool presCmdPool = VK_NULL_HANDLE;
		VulkanRenderer* renderer = nullptr;
		VkSurfaceKHR surface = VK_NULL_HANDLE;
		VulkanDevice* vulkanDevice = nullptr;
		VulkanInstance* vulkanInstance = nullptr;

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