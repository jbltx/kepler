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

/// Renderable mesh — references a pipeline by name (registered with the
/// renderer's pipeline registry) and the number of vertices to draw.
/// For the hello-triangle, vertex data lives in the shader (no vertex
/// buffer); later this struct grows to reference an asset UUID.
struct MeshComponent {
    std::string pipeline_name;
    u32 vertex_count = 0;
};

} // namespace kepler::ecs
