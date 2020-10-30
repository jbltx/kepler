#pragma once

#include <KeplerEngine/KeplerEngine_export.h>

#include <KeplerEngine/Vector4.h>

namespace KeplerEngine
{
    class KEPLER_ENGINE_EXPORT Color
    {
    public:
        explicit Color(float r, float g, float b, float a);
        Color();
        operator Vector4() const { return Vector4(r, g, b, a); };

        inline static Color clear() { return Color(0, 0, 0, 0); }

        float r;
        float g;
        float b;
        float a;
    };
} // namespace KeplerEngine
