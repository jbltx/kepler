#pragma once

#include "IComponent.h"
#include "../../Graphics/Material.h"

#include <cstdint>

namespace KeplerEngine
{
    struct KEPLER_ENGINE_EXPORT RendererComponent : public IComponent
    {
        Material** sharedMaterials  = nullptr;
        uint8_t sharedMaterialCount = 0;
    };
}