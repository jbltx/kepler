#include <gtest/gtest.h>
#include "kepler/scene/loader.hpp"
#include "kepler/scene/instantiate.hpp"
#include "kepler/ecs/world.hpp"
#include "kepler/ecs/components.hpp"

#include <filesystem>

namespace fs = std::filesystem;

TEST(SceneInstantiate, TriangleSceneProducesOneEntity) {
    auto def = kepler::scene::load_scene(
        fs::canonical(fs::current_path() / ".." / "..") /
        "projects" / "triangle" / "content" / "scenes" / "main.scene.yaml");
    ASSERT_TRUE(def.has_value());

    kepler::ecs::World world;
    kepler::scene::instantiate(world, *def);

    EXPECT_EQ(world.entity_count(), 1);

    bool found = false;
    world.raw().each([&](flecs::entity e, kepler::ecs::NameComponent& name,
                         kepler::ecs::MeshComponent& mesh) {
        if (name.name == "TriangleMesh") {
            EXPECT_EQ(mesh.pipeline_name, "triangle");
            EXPECT_EQ(mesh.vertex_count, 3u);
            found = true;
        }
    });
    EXPECT_TRUE(found);
}
