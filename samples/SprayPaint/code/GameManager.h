#pragma once

#include <KeplerEngine/IGameManager.h>
#include <KeplerEngine/IRenderPipeline.h>

class GameManager : public KeplerEngine::IGameManager
{
public:
	// Inherited from IGameManager
    virtual KeplerEngine::IRenderPipeline* getRenderPipeline();
	virtual void onDestroy();
	virtual void onStart();
	virtual void onUpdate();
};
