#pragma once

#include "RenderingContext.h"

namespace KeplerEngine
{
    class KEPLER_ENGINE_EXPORT IRenderPipeline
    {
    public:
        virtual void initResources() = 0;
        virtual void initSwapChainResources() = 0;
        virtual void preInitResources() = 0;
        virtual void releaseResources() = 0;
        virtual void releaseSwapChainResources() = 0;
        virtual void render(
            RenderingContext& context, const std::vector<CameraComponent*>& cameras) = 0;

        RenderingContext* renderingContext() const;
        void setRenderingContext(RenderingContext* context);

    private:
        RenderingContext *m_pRenderingContext = nullptr;
    };
}
