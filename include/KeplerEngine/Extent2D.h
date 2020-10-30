//
// Created by Mickael Bonfill on 2020-10-17.
//

#pragma once

#include <KeplerEngine/KeplerEngine_export.h>

namespace KeplerEngine
{
    class KEPLER_ENGINE_EXPORT Extent2D
    {
    public:
        explicit Extent2D(float width, float height) noexcept;
        Extent2D();

        Extent2D operator *(const Extent2D& other);
        bool operator ==(const Extent2D& other);
        bool operator !=(const Extent2D & other);

        bool isEmpty() const;

        float height = 0;
        float width = 0;
    };
}