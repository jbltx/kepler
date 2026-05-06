#include <gtest/gtest.h>
#include "kepler/ecs/world.hpp"
#include "kepler/ecs/components.hpp"

using namespace kepler::ecs;

TEST(MeshComponent, AttachAndQuery) {
    World world;
    auto entity = world.create_entity("Renderable");
    entity.set<MeshComponent>({"triangle", 3});

    auto* mesh = entity.get<MeshComponent>();
    ASSERT_NE(mesh, nullptr);
    EXPECT_EQ(mesh->pipeline_name, "triangle");
    EXPECT_EQ(mesh->vertex_count, 3u);
}

TEST(MeshComponent, DefaultsAreEmpty) {
    MeshComponent m{};
    EXPECT_TRUE(m.pipeline_name.empty());
    EXPECT_EQ(m.vertex_count, 0u);
}
