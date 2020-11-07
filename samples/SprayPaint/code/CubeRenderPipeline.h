#pragma once

#include <KeplerEngine/Graphics/IRenderPipeline.h>

using namespace KeplerEngine;

class CubeRenderPipeline : public IRenderPipeline
{
public:

    // IRenderPipeline
    virtual void render(
        RenderingContext& context, const std::vector<CameraComponent*>& cameras);

protected:
    //CommandBuffer *m_pCmdBuffer = nullptr;

    void render(RenderingContext& context, const CameraComponent& camera);

    // IRenderPipeline
    virtual void initResources() override;
    virtual void initSwapChainResources() override;
    virtual void preInitResources() override;
    virtual void releaseResources() override;
    virtual void releaseSwapChainResources() override;
};