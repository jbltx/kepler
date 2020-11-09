#pragma once

#include "../KeplerEngine_export.h"

namespace KeplerEngine
{
    class KEPLER_ENGINE_EXPORT Vector2
    {
    public:
        Vector2(float x, float y) noexcept;

        Vector2 operator-(const Vector2& other) const;

        float x = 0;
        float y = 0;
    };
}