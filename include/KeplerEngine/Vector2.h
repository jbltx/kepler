//
// Created by Mickael Bonfill on 2020-10-17.
//

#pragma once

#include <KeplerEngine/KeplerEngine_export.h>

namespace KeplerEngine
{
    class KEPLER_ENGINE_EXPORT Vector2
    {
    public:
        Vector2(float x, float y) noexcept;
        float x = 0;
        float y = 0;
    };
}