#pragma once

#include <KeplerEngine/KeplerEngine_export.h>

namespace KeplerEngine
{
    class KEPLER_ENGINE_EXPORT Vector4
    {
    public:
        explicit Vector4(float x, float y, float z, float w);
        Vector4();

        inline static Vector4 zero() { return Vector4(0, 0, 0, 0); }

        float x;
        float y;
        float z;
        float w;
    };
} // namespace KeplerEngine
