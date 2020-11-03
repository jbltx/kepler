#pragma once

#include <KeplerEngine/KeplerEngine_export.h>

namespace KeplerEngine
{
	class KEPLER_ENGINE_EXPORT IGameManager
	{
	public:
		IGameManager() noexcept;
		virtual ~IGameManager();

        virtual class IRenderPipeline *getRenderPipeline() = 0;
        
		virtual void onDestroy() = 0;
		virtual void onStart() = 0;
		virtual void onUpdate() = 0;
        
        
	};


	unsigned int KEPLER_ENGINE_EXPORT Factorial(unsigned int number);
}

