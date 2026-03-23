#pragma once

#include "kepler/core/types.hpp"
#include "kepler/ecs/components.hpp"

#include <flecs.h>
#include <string>

namespace kepler::ecs {

/// Wraps a Flecs world and registers Kepler's built-in components.
class World {
public:
    World();
    ~World();

    World(const World&) = delete;
    World& operator=(const World&) = delete;

    /// Create a new entity with a name and transform.
    flecs::entity create_entity(const std::string& name, const Transform& transform = {});

    /// Remove an entity from the world.
    void destroy_entity(flecs::entity entity);

    /// Run a single simulation tick.
    bool tick(float delta_time);

    /// Get the number of living entities that have a NameComponent.
    [[nodiscard]] i32 entity_count() const;

    /// Direct access to the underlying Flecs world.
    [[nodiscard]] flecs::world& raw() { return world_; }

private:
    flecs::world world_;
};

} // namespace kepler::ecs
