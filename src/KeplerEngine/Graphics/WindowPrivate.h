#pragma once

#include <KeplerEngine/Graphics/VulkanInstance.h>
#include <KeplerEngine/Math/Matrix4.h>
#include <KeplerEngine/Math/Extent2D.h>
#include <KeplerEngine/Graphics/RenderingContext.h>

#include <SDL2/SDL.h>

#include <map>

namespace KeplerEngine
{
	class VulkanInstance;
    class IRenderPipeline;
    class Window;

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

        std::vector<VkPhysicalDeviceProperties> availablePhysicalDevices();
		void beginFrame();
		bool checkDeviceLost(VkResult err);
		bool createDefaultRenderPass();
		void destroy() noexcept;
		void endFrame();
		void ensureStarted();
        VkFormat findSupportedFormat(
            const std::vector<VkFormat>& candidates,
            VkImageTiling tiling,
            VkFormatFeatureFlags features);
        void frameReady();
		void init();
		void processEvent(const SDL_Event* event);
		void recreateSwapChain() noexcept;
		void releaseSwapChain() noexcept;
        void render();
		void reset() noexcept;
		void setVisible(bool visible) noexcept;
        std::vector<VkExtensionProperties> supportedDeviceExtensions();
        void switchToRenderPipeline(IRenderPipeline* pipeline);
		void tryQuit() noexcept;

		enum Status {
			StatusUninitialized,
			StatusFail,
			StatusFailRetry,
			StatusDeviceReady,
			StatusReady
		};

        struct FrameResources {
            VkFence fence = VK_NULL_HANDLE;
            bool fenceWaitable = false;
            VkSemaphore imageSem = VK_NULL_HANDLE;
            VkSemaphore drawSem = VK_NULL_HANDLE;
            VkSemaphore presTransSem = VK_NULL_HANDLE;
            bool imageAcquired = false;
            bool imageSemWaitable = false;
        };

        static const int MAX_CONCURRENT_FRAME_COUNT = 3;

        VulkanInstance* inst              = nullptr;
        VkSurfaceKHR surface              = VK_NULL_HANDLE;
        VkSampleCountFlagBits sampleCount = VK_SAMPLE_COUNT_1_BIT;
        uint32_t gfxQueueFamilyIdx        = uint32_t(-1);
        uint32_t presQueueFamilyIdx       = uint32_t(-1);
        VkQueue presQueue                 = VK_NULL_HANDLE;
        VkCommandPool cmdPool             = VK_NULL_HANDLE;
        VkCommandPool presCmdPool         = VK_NULL_HANDLE;
        uint32_t hostVisibleMemIndex      = uint32_t(-1);
        uint32_t deviceLocalMemIndex      = uint32_t(-1);
        VkPresentModeKHR presentMode      = VK_PRESENT_MODE_FIFO_KHR;
        int frameLag                      = MAX_CONCURRENT_FRAME_COUNT;
        RenderingContext m_context        = {};
        IRenderPipeline* m_pPrevRenderer  = nullptr;
        IRenderPipeline* m_pRenderer      = nullptr;
        bool m_bRendererInitialized       = false;
        VkSwapchainKHR swapChain          = VK_NULL_HANDLE;
        bool swapChainSupportsReadBack    = false;
        uint32_t currentFrame             = 0;
        VkDeviceMemory dsMem              = VK_NULL_HANDLE;
        VkImage dsImage                   = VK_NULL_HANDLE;
        VmaAllocation dsImageAlloc        = VK_NULL_HANDLE;
        VkImageView dsView                = VK_NULL_HANDLE;
        bool framePending                 = false;
        Matrix4 m_clipCorrect             = Matrix4();
        SDL_Window* sdlWindow             = nullptr;
        Status status                     = StatusUninitialized;
        bool visible                      = false;
        uint32_t wId                      = 0;

        FrameResources frameRes[MAX_CONCURRENT_FRAME_COUNT];
        std::vector<VkPhysicalDeviceProperties> physDevProps;
        std::vector<const char*> requestedDevExtensions;
        std::map<VkPhysicalDevice, std::vector<VkExtensionProperties> > supportedDevExtensions;
        std::vector<VkFormat> requestedColorFormats;
	};
}
