#pragma once

#include "Vector2.h"

namespace KeplerEngine
{
    class KEPLER_ENGINE_EXPORT Bounds2
    {
    public:
        Bounds2(const Vector2& min, const Vector2& max);
        explicit Bounds2();

    private:
        Vector2 m_min;
        Vector2 m_max;
    };
}