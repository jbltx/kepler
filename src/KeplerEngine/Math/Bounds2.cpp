#include <KeplerEngine/Math/Bounds2.h>

using namespace KeplerEngine;

Bounds2::Bounds2(const Vector2& min, const Vector2& max)
	: m_min(min)
	, m_max(max)
{

}

Bounds2::Bounds2()
	: Bounds2({ 0,0 }, { 0,0 })
{

}