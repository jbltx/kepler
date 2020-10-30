#pragma once

#include <KeplerEngine/KeplerEngine_export.h>

#include <KeplerEngine/Vector4.h>

#define DEG2RAD 0.01745329251

namespace KeplerEngine
{
    class KEPLER_ENGINE_EXPORT Matrix4
    {
    public:
        Vector4 column(int index) const;
    };
} // namespace KeplerEngine
