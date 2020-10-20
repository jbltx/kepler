//
// Created by Mickael Bonfill on 2020-10-12.
//

#pragma once

#include <KeplerEngine/Window.h>

#include <volk.h>
#include <SDL2/SDL.h>

struct SDL_Window;

namespace KeplerEngine
{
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
		void reset();
		void setVisible(bool visible);

		Window* q = nullptr;

		SDL_Window* sdlWindow = nullptr;
		uint32_t wId = 0;

		bool visible = false;

		VulkanInstance *vulkanInstance = nullptr;
		VulkanRenderer* renderer = nullptr;
		VkSurfaceKHR surface = VK_NULL_HANDLE;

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