#include <KeplerEngine/Core/Color.h>

using namespace KeplerEngine;

///////////////////////////////////////////////////////////////////////////////

Color::Color(float r, float g, float b, float a)
	: m_r(r)
	, m_g(g)
	, m_b(b)
	, m_a(a)
{
}

///////////////////////////////////////////////////////////////////////////////

Color::Color()
	: Color(0,0,0,0)
{

}

///////////////////////////////////////////////////////////////////////////////

Color Color::fromUInt8(uint8_t m_r, uint8_t m_g, uint8_t m_b, uint8_t m_a)
{
    return Color(
        1.0f / static_cast<float>(m_r),
        1.0f / static_cast<float>(m_g),
        1.0f / static_cast<float>(m_b),
        1.0f / static_cast<float>(m_a)
    );
}