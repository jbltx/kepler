#pragma once

#include <KeplerEngine/Graphics/IRenderPipeline.h>

using namespace KeplerEngine;

class TriangleRenderPipeline : public IRenderPipeline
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
    VkPipeline m_pipeline = VK_NULL_HANDLE;
    VkPipelineLayout m_layout = VK_NULL_HANDLE;
};