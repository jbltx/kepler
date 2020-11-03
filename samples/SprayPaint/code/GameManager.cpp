#include "GameManager.h"

using namespace KeplerEngine;

class CubeRenderPipeline : public IRenderPipeline
{
public:
    virtual void render(
        RenderingContext& context, const std::vector<Camera*>& cameras)
    {
        
    }
};

IRenderPipeline* GameManager::getRenderPipeline()
{
    return new CubeRenderPipeline();
}

void GameManager::onDestroy()
{
}

void GameManager::onStart()
{

}

void GameManager::onUpdate()
{
}
