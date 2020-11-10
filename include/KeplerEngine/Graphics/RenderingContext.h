#pragma once

#include "../Gameplay/Components/CameraComponent.h"
#include "VulkanInstance.h"
#include "../Math/Extent2D.h"
#include "Material.h"

#include <string>
#include <vector>

namespace KeplerEngine
{
    class Window;
    class WindowPrivate;

#ifdef UNITY_SRP

    enum RenderBufferLoadAction
    {
        Load,
        Clear,
        DontCare
    };

    enum RenderBufferStoreAction
    {
        Store,
        Resolve,
        StoreAndResolve,
        DontCare
    };

    enum GraphicsFormat {

    };

    enum RenderTextureFormat {

    };

    class RangeInt
    {
    public:
        RangeInt(int min, int max);

        int max() const;
        int min() const;
    };

    class AttachmentDescriptor
    {
    public:
        AttachmentDescriptor(RenderTextureFormat fmt);

        Color clearColor() const;
        bool clearDepth() const;
        bool clearStencil() const;
        void configureClear(Color clearColor, float clearDepth, uint32_t clearStencil);
        void configureResolveTarget(int target);
        void configureTarget(int target, bool loadExistingContents, bool storeResults);
        RenderTextureFormat format() const;
        GraphicsFormat graphicsFormat() const;
        RenderBufferLoadAction loadAction() const;
        int loadStoreTarget() const;
        int resolveTarget() const;
        RenderBufferStoreAction storeAction() const;
    };

    struct CullingResults
    {

    };

    class SortingSettings
    {

    };

    class DrawingSettings
    {
    public:
        DrawingSettings(const std::string &shaderPassName, const SortingSettings &sortingSettings);

        bool enableDynamicBatching() const;
        Material* overrideMaterial() const;
        SortingSettings sortingSettings() const;
    };

    class FilteringSettings
    {
    public:
        FilteringSettings(const RangeInt& renderQueueRange);

        RangeInt renderQueueRange() const;
    };

    struct RenderStateBlock
    {

    };

    struct ShadowDrawingSettings
    {

    };

    struct CommandBuffer
    {

    };

    struct GizmoSubset
    {

    };

    struct ScriptableCullingParameters
    {

    };

#else 

    struct ImageResource
    {
        VkImage image                   = VK_NULL_HANDLE;
        VkImageView imageView           = VK_NULL_HANDLE;
        VkCommandBuffer cmdBuf          = VK_NULL_HANDLE;
        VkFence cmdFence                = VK_NULL_HANDLE;
        bool cmdFenceWaitable           = false;
        VkFramebuffer fb                = VK_NULL_HANDLE;
        VkCommandBuffer presTransCmdBuf = VK_NULL_HANDLE;
        VkImage msaaImage               = VK_NULL_HANDLE;
        VkImageView msaaImageView       = VK_NULL_HANDLE;
    };

#endif



    class KEPLER_ENGINE_EXPORT RenderingContext
    {
#ifdef UNITY_SRP

    public:
        void beginRenderPass(int width, int height, int samples, const std::vector<AttachmentDescriptor> &attachments, int depthAttachmentIndex = -1);
        void beginSubPass(const std::vector<Color> &colors, const std::vector<int> &inputs, bool isDepthReadOnly, bool isStencilReadOnly);
        CameraComponent* camera(size_t index);
        size_t cameraCount();
        CullingResults cull(ScriptableCullingParameters* parameters);
        void drawGizmos(const CameraComponent& camera, const GizmoSubset& gizmoSubset);
        void drawRenderers(const CullingResults &cullingResults, DrawingSettings* drawingSettings, FilteringSettings* filteringSettings, RenderStateBlock* stateBlock);
        void drawShadows(ShadowDrawingSettings* settings);
        void drawSkybox(const CameraComponent& camera);
        void drawUIOverlay(const CameraComponent& camera);
        void drawWireOverlay(const CameraComponent& camera);
        void endRenderPass();
        void endSubPass();
        void executeCommandBuffer(const CommandBuffer& commandBuffer);
        void setupCameraProperties(const CameraComponent& camera);
        void submit();

    private:
        void validate();
        
#else

    public:

        static const int MAX_SWAPCHAIN_BUFFER_COUNT = 3;

        VmaAllocator allocator() const;
        void copyBuffer(VkBuffer srcBuffer, VkBuffer dstBuffer, VkDeviceSize size);
        void createBuffer(
            VkDeviceSize bufferSize,
            const void* data,
            VkBufferUsageFlags bufferUsage,
            VmaMemoryUsage memoryUsage,
            VkBuffer* buffer, VmaAllocation* bufferMemory);
        VkShaderModule createShaderModule(const std::string& filename);
        int currentImage() const;
        VkFramebuffer currentFrameBuffer() const;
        VkCommandBuffer currentMainCommandBuffer() const;
        VolkDeviceTable* devFuncs() const;
        VkDevice device() const;
        VkFormat depthFormat() const;
        uint32_t findMemoryType(uint32_t typeFilter, VkMemoryPropertyFlags properties);
        VkQueue graphicsQueue() const;
        VkRenderPass mainRenderPass() const;
        VkPhysicalDevice physicalDevice() const;
        VkSurfaceFormatKHR surfaceFormat() const;
        uint32_t swapChainImageCount() const;
        VkExtent2D swapChainImageSize() const;
        VkCommandBuffer tempCommandBuffer() const;
#endif

    private:

        uint32_t m_currentImage              = 0;
        VkFormat m_depthFormat               = VK_FORMAT_UNDEFINED;
        ImageResource m_imageRes[MAX_SWAPCHAIN_BUFFER_COUNT];
        VmaAllocator m_pAllocator            = nullptr;
        VolkDeviceTable* m_pDevFuncs         = nullptr;
        VkDevice m_pDevice                   = VK_NULL_HANDLE;
        VkQueue m_pGfxQueue                  = VK_NULL_HANDLE;
        VkRenderPass m_pMainRenderPass       = VK_NULL_HANDLE;
        VkCommandBuffer m_pTempCommandBuffer = VK_NULL_HANDLE;
        VkSurfaceFormatKHR m_surfaceFormat   = {};
        int m_swapChainBufferCount           = MAX_SWAPCHAIN_BUFFER_COUNT;
        VkExtent2D m_swapChainImageSize      = {};

        std::vector<VkPhysicalDevice> m_physicalDevices;
        int m_physicalDeviceIndex = -1;

        friend WindowPrivate;
    };
} // namespace KeplerEngine
