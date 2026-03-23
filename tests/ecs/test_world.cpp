#include <gtest/gtest.h>
#include "kepler/ecs/world.hpp"

TEST(ECSWorld, CreateAndDestroyEntity) {
    kepler::ecs::World world;

    auto e = world.create_entity("Player");
    EXPECT_TRUE(e.is_alive());
    EXPECT_EQ(world.entity_count(), 1);

    world.destroy_entity(e);
    EXPECT_EQ(world.entity_count(), 0);
}

TEST(ECSWorld, EntityHasComponents) {
    kepler::ecs::World world;

    kepler::Transform t;
    t.position = {10.0f, 0.0f, 0.0f};

    auto e = world.create_entity("Box", t);
    EXPECT_TRUE(e.has<kepler::ecs::TransformComponent>());
    EXPECT_TRUE(e.has<kepler::ecs::NameComponent>());

    auto* tc = e.get<kepler::ecs::TransformComponent>();
    EXPECT_NEAR(tc->local.position.x, 10.0f, 1e-6f);

    auto* nc = e.get<kepler::ecs::NameComponent>();
    EXPECT_EQ(nc->name, "Box");
}

TEST(ECSWorld, Tick) {
    kepler::ecs::World world;
    world.create_entity("A");
    EXPECT_TRUE(world.tick(1.0f / 60.0f));
}
