#include "GameManager.h"

#include "CubeRenderPipeline.h"

using namespace KeplerEngine;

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
