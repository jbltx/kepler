#pragma once

#include <KeplerEngine/IRenderPipeline.h>

using namespace KeplerEngine;

class CubeRenderPipeline : public IRenderPipeline
{
public:
    virtual void render(
        RenderingContext& context, const std::vector<Camera*>& cameras)
    {

    }
};