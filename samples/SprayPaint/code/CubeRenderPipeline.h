#pragma once

#include <KeplerEngine/IRenderPipeline.h>

#include <KeplerEngine/CommandBuffer.h>

using namespace KeplerEngine;

class CubeRenderPipeline : public IRenderPipeline
{
public:
    virtual void render(
        RenderingContext& context, const std::vector<Camera*>& cameras)
    {
        for (Camera* camera : cameras)
        {
            render(context, *camera);
        }
    }

protected:
    CommandBuffer m_pCmdBuffer;

    void render(RenderingContext& context, const Camera& camera)
    {
        m_pCmdBuffer.clearRenderTarget(true, true, Color::clear());

        m_pCmdBuffer.beginSample(camera.name());

        m_pCmdBuffer.endSample(camera.name());
    }
};