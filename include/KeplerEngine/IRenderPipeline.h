#pragma once

#include "RenderingContext.h"

namespace KeplerEngine
{
    class KEPLER_ENGINE_EXPORT IRenderPipeline
    {
    public:
        virtual void render(
            RenderingContext& context, const std::vector<Camera*>& cameras) = 0;

    };
}
