#pragma once

#include "kepler/core/math.hpp"
#include "kepler/core/types.hpp"

#include <optional>
#include <string>
#include <vector>

namespace kepler::scene {

/// YAML-parsed transform fragment for an entity (all fields optional;
/// missing axes default to identity).
struct TransformDef {
    Vec3 position{0.0f, 0.0f, 0.0f};
    Vec3 scale   {1.0f, 1.0f, 1.0f};
    Quat rotation{1.0f, 0.0f, 0.0f, 0.0f};
};

/// YAML-parsed mesh fragment — references a pipeline by name.
struct MeshDef {
    std::string pipeline;
    u32 vertex_count = 0;
};

/// One entity declared in a scene file. Components are individually optional;
/// presence of the field implies presence of the component.
struct EntityDef {
    std::string                name;
    std::optional<TransformDef> transform;
    std::optional<MeshDef>      mesh;
};

/// In-memory model of a `*.scene.yaml`.
struct SceneDef {
    std::vector<EntityDef> entities;
};

} // namespace kepler::scene
