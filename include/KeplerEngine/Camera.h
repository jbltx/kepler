//
// Created by Mickael Bonfill on 2020-10-19.
//

#pragma once

#include <KeplerEngine/KeplerEngine_export.h>

#include <KeplerEngine/Color.h>

#include <string>

namespace KeplerEngine
{
    enum class CameraClearFlags : uint8_t
    {
        None = 0,
        Depth = 1,
        Color = 2,
    };

    inline constexpr int
        operator&(CameraClearFlags x, CameraClearFlags y)
    {
        return static_cast<int>
            (static_cast<int>(x) & static_cast<int>(y));
    }

    class KEPLER_ENGINE_EXPORT Camera
    {
    public:

        Color backgroundColor() const;
        CameraClearFlags clearFlags() const;
        std::string name() const;
        void setColor(const Color& name);
        void setName(const std::string& name);
        bool tryCullData(class CullData* data) const;
    };
}