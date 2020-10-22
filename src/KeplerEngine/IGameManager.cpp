#include <KeplerEngine/IGameManager.h>

IGameManager::IGameManager() noexcept
{ 
}

unsigned int KeplerEngine::Factorial(unsigned int number) {
	return number <= 1 ? number : KeplerEngine::Factorial(number - 1) * number;
}