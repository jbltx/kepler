#pragma once

#include "kepler/core/math.hpp"

#include <string>

namespace kepler::ecs {

/// Core transform component attached to spatial entities.
struct TransformComponent {
    Transform local;
    Mat4 world_matrix{1.0f};
};

/// Tag marking an entity as the root of a scene.
struct SceneRoot {};

/// A human-readable name for an entity.
struct NameComponent {
    std::string name;
};

} // namespace kepler::ecs
