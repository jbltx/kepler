#include <gtest/gtest.h>
#include "kepler/scene/loader.hpp"

#include <filesystem>

namespace fs = std::filesystem;
using kepler::scene::load_scene;

namespace {
fs::path repo_root() { return fs::canonical(fs::current_path() / ".." / ".."); }
}

TEST(SceneLoader, LoadsTriangleScene) {
    auto def = load_scene(repo_root() / "projects" / "triangle" /
                          "content" / "scenes" / "main.scene.yaml");
    ASSERT_TRUE(def.has_value());
    ASSERT_EQ(def->entities.size(), 1u);
    const auto& e = def->entities[0];
    EXPECT_EQ(e.name, "TriangleMesh");
    ASSERT_TRUE(e.transform.has_value());
    EXPECT_EQ(e.transform->position.x, 0.0f);
    ASSERT_TRUE(e.mesh.has_value());
    EXPECT_EQ(e.mesh->pipeline, "triangle");
    EXPECT_EQ(e.mesh->vertex_count, 3u);
}

TEST(SceneLoader, MissingFileReturnsNullopt) {
    EXPECT_FALSE(load_scene("/nope/missing.scene.yaml").has_value());
}
