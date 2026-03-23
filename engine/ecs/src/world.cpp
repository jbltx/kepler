#include "kepler/ecs/world.hpp"
#include "kepler/core/log.hpp"

namespace kepler::ecs {

World::World() {
    // Register built-in components
    world_.component<TransformComponent>();
    world_.component<NameComponent>();
    world_.component<SceneRoot>();

    Log::write(LogLevel::Info, "ECS", "World created");
}

World::~World() {
    Log::write(LogLevel::Info, "ECS", "World destroyed");
}

flecs::entity World::create_entity(const std::string& name, const Transform& transform) {
    NameComponent nc;
    nc.name = name;

    TransformComponent tc;
    tc.local = transform;
    tc.world_matrix = transform.to_matrix();

    auto entity = world_.entity(name.c_str())
        .set<NameComponent>(nc)
        .set<TransformComponent>(tc);

    return entity;
}

void World::destroy_entity(flecs::entity entity) {
    entity.destruct();
}

bool World::tick(float delta_time) {
    return world_.progress(delta_time);
}

i32 World::entity_count() const {
    i32 count = 0;
    const_cast<flecs::world&>(world_).each<const NameComponent>(
        [&count](const NameComponent&) { ++count; });
    return count;
}

} // namespace kepler::ecs
