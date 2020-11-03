//
// Created by Mickael Bonfill on 2020-10-12.
//

#pragma once

#include <KeplerEngine/Window.h>

#include <KeplerEngine/VulkanInstance.h>
#include <KeplerEngine/Matrix4.h>
#include <SDL2/SDL.h>

#include <map>

struct SDL_Window;

namespace KeplerEngine
{
	class VulkanInstance;

	class WindowPrivate
	{
		Window* q = nullptr;

	public:
		explicit WindowPrivate(Window *window);
		WindowPrivate(const WindowPrivate & s) = default;
		WindowPrivate(WindowPrivate && s) = default;
		WindowPrivate& operator=(const WindowPrivate & s) = default;
		WindowPrivate& operator=(WindowPrivate && s) = default;
		~WindowPrivate();

		void beginFrame();
		bool checkDeviceLost(VkResult err);
        uint32_t chooseTransientImageMemType(VkImage img, uint32_t startIndex);
		bool createDefaultRenderPass();
        bool createTransientImage(VkFormat format,
            VkImageUsageFlags usage,
            VkImageAspectFlags aspectMask,
            VkImage* images,
            VkDeviceMemory* mem,
            VkImageView* views,
            int count);
		void destroy() noexcept;
		void endFrame();
		void ensureStarted();
        void frameReady();
		void init();
		void processEvent(const SDL_Event* event);
		void recreateSwapChain() noexcept;
		void releaseSwapChain() noexcept;
        void renderPipeline(class IRenderPipeline* renderPipeline);
		void reset() noexcept;
		void setVisible(bool visible) noexcept;
		void tryQuit() noexcept;
		//void update();

		enum Status {
			StatusUninitialized,
			StatusFail,
			StatusFailRetry,
			StatusDeviceReady,
			StatusReady
		};
		
		SDL_Window* sdlWindow = nullptr;
		uint32_t wId = 0;
		bool visible = false;


        Status status = StatusUninitialized;
        VulkanInstance* inst = nullptr;
        VkSurfaceKHR surface = VK_NULL_HANDLE;
        int physDevIndex = 0;
        std::vector<VkPhysicalDevice> physDevs;
        std::vector<VkPhysicalDeviceProperties> physDevProps;
        std::vector<const char*> requestedDevExtensions;
        std::map<VkPhysicalDevice, std::vector<VkExtensionProperties> > supportedDevExtensions;
        std::vector<VkFormat> requestedColorFormats;
        VkSampleCountFlagBits sampleCount = VK_SAMPLE_COUNT_1_BIT;
        VkDevice dev = VK_NULL_HANDLE;
        VolkDeviceTable* devFuncs;
        uint32_t gfxQueueFamilyIdx;
        uint32_t presQueueFamilyIdx;
        VkQueue gfxQueue;
        VkQueue presQueue;
        VkCommandPool cmdPool = VK_NULL_HANDLE;
        VkCommandPool presCmdPool = VK_NULL_HANDLE;
        uint32_t hostVisibleMemIndex;
        uint32_t deviceLocalMemIndex;
        VkFormat colorFormat;
        VkColorSpaceKHR colorSpace;
        VkFormat dsFormat = VK_FORMAT_D24_UNORM_S8_UINT;
        static const int MAX_SWAPCHAIN_BUFFER_COUNT = 3;
        static const int MAX_FRAME_LAG = Window::MAX_CONCURRENT_FRAME_COUNT;
        VkPresentModeKHR presentMode = VK_PRESENT_MODE_FIFO_KHR;
        int swapChainBufferCount = 2;
        int frameLag = 2;
        Extent2D swapChainImageSize;
        VkSwapchainKHR swapChain = VK_NULL_HANDLE;
        bool swapChainSupportsReadBack = false;
        struct ImageResources {
            VkImage image = VK_NULL_HANDLE;
            VkImageView imageView = VK_NULL_HANDLE;
            VkCommandBuffer cmdBuf = VK_NULL_HANDLE;
            VkFence cmdFence = VK_NULL_HANDLE;
            bool cmdFenceWaitable = false;
            VkFramebuffer fb = VK_NULL_HANDLE;
            VkCommandBuffer presTransCmdBuf = VK_NULL_HANDLE;
            VkImage msaaImage = VK_NULL_HANDLE;
            VkImageView msaaImageView = VK_NULL_HANDLE;
        } imageRes[MAX_SWAPCHAIN_BUFFER_COUNT];
        VkDeviceMemory msaaImageMem = VK_NULL_HANDLE;
        uint32_t currentImage;
        struct FrameResources {
            VkFence fence = VK_NULL_HANDLE;
            bool fenceWaitable = false;
            VkSemaphore imageSem = VK_NULL_HANDLE;
            VkSemaphore drawSem = VK_NULL_HANDLE;
            VkSemaphore presTransSem = VK_NULL_HANDLE;
            bool imageAcquired = false;
            bool imageSemWaitable = false;
        } frameRes[MAX_FRAME_LAG];
        uint32_t currentFrame;
        VkRenderPass defaultRenderPass = VK_NULL_HANDLE;
        VkDeviceMemory dsMem = VK_NULL_HANDLE;
        VkImage dsImage = VK_NULL_HANDLE;
        VkImageView dsView = VK_NULL_HANDLE;
        bool framePending = false;
        Matrix4 m_clipCorrect;
	};
}
