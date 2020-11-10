#pragma once

#include <KeplerEngine/Graphics/IRenderPipeline.h>

using namespace KeplerEngine;

class Triangle3RenderPipeline : public IRenderPipeline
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
    VkPipeline m_pipeline              = VK_NULL_HANDLE;
    VkPipelineLayout m_layout          = VK_NULL_HANDLE;

    VkBuffer m_vertexBuffer            = VK_NULL_HANDLE;
    VmaAllocation m_vertexBufferAlloc  = VK_NULL_HANDLE;

    VkBuffer m_indexBuffer             = VK_NULL_HANDLE;
    VmaAllocation m_indexBufferAlloc   = VK_NULL_HANDLE;
};