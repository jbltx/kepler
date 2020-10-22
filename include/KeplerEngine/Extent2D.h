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
        Extent2D(float width, float height) noexcept;

        float height = 0;
        float width = 0;
    };
}