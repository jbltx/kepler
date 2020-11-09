#pragma once

#include "Vector2.h"
#include "Extent2D.h"

namespace KeplerEngine
{
    class KEPLER_ENGINE_EXPORT Bounds2
    {
    public:
        Bounds2(const Vector2& min, const Vector2& max);
        explicit Bounds2();

        Extent2D extent() const;
        float height() const;

        Vector2 max() const;
        Vector2 min() const;

        float width() const;

    private:
        Vector2 m_min;
        Vector2 m_max;
    };
}