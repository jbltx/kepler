#pragma once

#include "Camera.h"

#include <vector>

namespace KeplerEngine
{
    class KEPLER_ENGINE_EXPORT RenderingContext
    {
    public:
        explicit RenderingContext();
        ~RenderingContext();

        void drawRenderers(const std::vector<class VisibleRenderer>& renderers, uint8_t queueStart, uint8_t queueEnd);
        void drawSkyBox(const Camera& camera);
        void executeCommandBuffer(class CommandBuffer& buffer);
        void setupCamera(const Camera& camera);
        void submit();
    private:
        class RenderingContextPrivate* d = nullptr;
        friend class WindowPrivate;
    };
} // namespace KeplerEngine
