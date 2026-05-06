#pragma once

#include "kepler/scene/scene_def.hpp"

namespace kepler::ecs { class World; }

namespace kepler::scene {

/// Materialize every EntityDef in `def` into the given world: creates one
/// flecs entity per definition with NameComponent + TransformComponent +
/// (optionally) MeshComponent.
void instantiate(ecs::World& world, const SceneDef& def);

} // namespace kepler::scene
