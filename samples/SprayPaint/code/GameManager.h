#pragma once

#include <KeplerEngine/Gameplay/IGameManager.h>

namespace KeplerEngine
{
	class IRenderPipeline;
}

class SprayPaint : public KeplerEngine::IGameManager
{
public:
	// Inherited from IGameManager
    virtual KeplerEngine::IRenderPipeline* getRenderPipeline();
	virtual void onDestroy();
	virtual void onStart();
	virtual void onUpdate();
};
