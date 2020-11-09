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

Extent2D Bounds2::extent() const
{
	return Extent2D(width(), height());
}

float Bounds2::height() const
{
	return (m_max - m_min).y;
}

Vector2 Bounds2::max() const
{
	return m_max;
}

Vector2 Bounds2::min() const
{
	return m_min;
}

float Bounds2::width() const
{
	return (m_max - m_min).x;
}