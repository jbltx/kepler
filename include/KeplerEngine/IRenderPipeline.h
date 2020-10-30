#pragma once

#include <KeplerEngine/Camera.h>

#include <vector>

namespace KeplerEngine
{
    class KEPLER_ENGINE_EXPORT RenderingContext
    {
    public:
        void drawRenderers(const std::vector<class VisibleRenderer>& renderers, uint8_t queueStart, uint8_t queueEnd);
        void drawSkyBox(const Camera& camera);
        void executeCommandBuffer(class CommandBuffer& buffer);
        void setupCamera(const Camera& camera);
        void submit();
    };

    class KEPLER_ENGINE_EXPORT IRenderPipeline
    {
    protected:
        virtual void render(
            RenderingContext& context, const std::vector<Camera*>& cameras);

    };
}