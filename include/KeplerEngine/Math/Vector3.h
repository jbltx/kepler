#pragma once

#include "../KeplerEngine_export.h"

namespace KeplerEngine
{
    class KEPLER_ENGINE_EXPORT Vector3
    {
    public:
        explicit Vector3();
        Vector3(float x, float y, float z);

        float x;
        float y;
        float z;
    };
}