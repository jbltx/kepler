#pragma once

#include <KeplerEngine/Graphics/IRenderPipeline.h>

using namespace KeplerEngine;

class CubeRenderPipeline : public IRenderPipeline
{
public:
    // IRenderPipeline
    virtual void render(const std::vector<CameraComponent*>& cameras);

protected:
    // IRenderPipeline
    virtual void initResources();
    virtual void initSwapChainResources();
    virtual void preInitResources();
    virtual void releaseResources();
    virtual void releaseSwapChainResources();

private:
    void render(CameraComponent* camera);

    void createTexture(uint32_t w, uint32_t h);
    void createMesh();

    uint32_t g_IndexCount              = 0;
    VkBuffer g_hIndexBuffer            = VK_NULL_HANDLE;
    VkBuffer g_hVertexBuffer           = VK_NULL_HANDLE;
    VmaAllocation g_hIndexBufferAlloc  = VK_NULL_HANDLE;
    VmaAllocation g_hVertexBufferAlloc = VK_NULL_HANDLE;

    

    VkPipeline g_hPipeline = VK_NULL_HANDLE;
    VkPipelineLayout g_hPipelineLayout = VK_NULL_HANDLE;


    VkDescriptorSetLayout g_hDescriptorSetLayout = VK_NULL_HANDLE;
    VkDescriptorPool g_hDescriptorPool = VK_NULL_HANDLE;
    VkDescriptorSet g_hDescriptorSet = VK_NULL_HANDLE;

    VkSampler g_hSampler = VK_NULL_HANDLE;
    VkImageView g_hTextureImageView = VK_NULL_HANDLE;
    VkImage g_hTextureImage = VK_NULL_HANDLE;
    VmaAllocation g_hTextureImageAlloc = VK_NULL_HANDLE;

/*
    

    

    VmaAllocator g_hAllocator          = VMA_NULL;
    VkCommandBuffer g_hTemporaryCommandBuffer = VK_NULL_HANDLE;
    VkDevice g_hDevice = VK_NULL_HANDLE;
    VkCommandPool g_hCommandPool = VK_NULL_HANDLE;
    
    
    
    VkRenderPass g_hRenderPass = VK_NULL_HANDLE;
    */
};