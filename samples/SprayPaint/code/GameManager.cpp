#include "GameManager.h"

#include "CubeRenderPipeline.h"

#include <KeplerEngine/Graphics/IRenderPipeline.h>

using namespace KeplerEngine;

IRenderPipeline* SprayPaint::getRenderPipeline()
{
    return new CubeRenderPipeline();
}

void SprayPaint::onDestroy()
{
}

void SprayPaint::onStart()
{

}

void SprayPaint::onUpdate()
{
}
