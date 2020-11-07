#pragma once

#include "IComponent.h"
#include "../../Graphics/Mesh.h"

namespace KeplerEngine
{
    struct KEPLER_ENGINE_EXPORT MeshComponent : IComponent
    {
        Mesh* sharedMesh;
    };
}