#pragma once

#include "../KeplerEngine_export.h"

namespace KeplerEngine
{
    class KEPLER_ENGINE_EXPORT Extent2D
    {
    public:
        Extent2D(float width, float height) noexcept;
        explicit Extent2D();

        Extent2D operator *(const Extent2D& other);
        bool operator ==(const Extent2D& other);
        bool operator !=(const Extent2D & other);

        float height() const;
        bool isEmpty() const;
        float width() const;

    private:
        float m_height = 0;
        float m_width = 0;
    };
}