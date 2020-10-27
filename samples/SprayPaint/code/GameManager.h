#pragma once

#include <KeplerEngine/IGameManager.h>

class GameManager : public KeplerEngine::IGameManager
{
public:
	// Inherited from IGameManager
	virtual void onDestroy();
	virtual void onStart();
	virtual void onUpdate();
};