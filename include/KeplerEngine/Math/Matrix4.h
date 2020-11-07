#pragma once

#include "Vector4.h"

namespace KeplerEngine
{
    class KEPLER_ENGINE_EXPORT Matrix4
    {
    public:
        Vector4 column(int index) const;
    };
} // namespace KeplerEngine
