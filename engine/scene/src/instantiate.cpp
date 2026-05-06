#include "kepler/scene/instantiate.hpp"
#include "kepler/ecs/world.hpp"
#include "kepler/ecs/components.hpp"

namespace kepler::scene {

void instantiate(ecs::World& world, const SceneDef& def) {
    for (const auto& e : def.entities) {
        Transform local{};
        if (e.transform) {
            local.position = e.transform->position;
            local.scale    = e.transform->scale;
            local.rotation = e.transform->rotation;
        }
        auto entity = world.create_entity(e.name, local);

        if (e.mesh) {
            ecs::MeshComponent mc{};
            mc.pipeline_name = e.mesh->pipeline;
            mc.vertex_count  = e.mesh->vertex_count;
            entity.set<ecs::MeshComponent>(mc);
        }
    }
}

} // namespace kepler::scene
