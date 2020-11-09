#include <KeplerEngine/Math/Vector2.h>

using namespace KeplerEngine;

Vector2::Vector2(float x, float y) noexcept
    : x(x)
    , y(y)
{

}

Vector2 Vector2::operator-(const Vector2& other) const
{
    return Vector2(x - other.x, y - other.y);
}