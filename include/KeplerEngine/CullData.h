#pragma once

#include <KeplerEngine/KeplerEngine_export.h>

#include <KeplerEngine/Color.h>
#include <KeplerEngine/Matrix4.h>

#include <vector>

namespace KeplerEngine
{
    enum class LightType
    {
        Directionnal,
        Spot,
    };

    struct KEPLER_ENGINE_EXPORT VisibleLight
    {
        Color finalColor;
        LightType lightType;
        Matrix4 localToWorld;
        float range;
        float spotAngle;
    };

    struct KEPLER_ENGINE_EXPORT VisibleRenderer
    {
    };

    struct KEPLER_ENGINE_EXPORT CullData
    {
        std::vector<VisibleRenderer> visibleRenderers;
        std::vector<VisibleLight> visibleLights;
    };
} // namespace KeplerEngine
