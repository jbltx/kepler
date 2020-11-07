#pragma once

#include "IComponent.h"
#include "../../Core/Color.h"
#include "../../Math/Bounds2.h"

namespace KeplerEngine
{
    enum class CameraClearFlags : uint8_t
    {
        None  = 0x0,
        Depth = 0x1,
        Color = 0x2,
    };

    inline constexpr int
        operator&(CameraClearFlags x, CameraClearFlags y)
    {
        return static_cast<int>
            (static_cast<int>(x) & static_cast<int>(y));
    }

    inline constexpr int
        operator|(CameraClearFlags x, CameraClearFlags y)
    {
        return static_cast<int>
            (static_cast<int>(x) | static_cast<int>(y));
    }

    struct KEPLER_ENGINE_EXPORT CameraComponent : IComponent
    {
        Color backgroundColor = Color::clear();
        int clearFlags = (CameraClearFlags::Color | CameraClearFlags::Depth);
        float farClip = 1000.0f;
        float fov = 67.0f;
        float nearClip = 0.01f;
        Bounds2 screenArea = { { 0, 0 }, { 1, 1 } };
    };
}