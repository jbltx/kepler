#pragma once

#include "../Math/Vector4.h"

#include <cstdint>

namespace KeplerEngine
{
    class KEPLER_ENGINE_EXPORT Color
    {
    public:
        explicit Color(float r, float g, float b, float a);
        Color();
        operator Vector4() const { return Vector4(m_r, m_g, m_b, m_a); };

        inline static Color clear() { return Color(0, 0, 0, 0); }

        static Color fromUInt8(uint8_t m_r, uint8_t m_g, uint8_t m_b, uint8_t m_a);

    private:
        float m_r;
        float m_g;
        float m_b;
        float m_a;
    };
} // namespace KeplerEngine
