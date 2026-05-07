#include <gtest/gtest.h>
#include "kepler/project/loader.hpp"

#include <filesystem>
#include <fstream>

namespace fs = std::filesystem;
using kepler::project::load_project;

namespace {

fs::path repo_root() {
    // Tests run from build/, so two levels up reaches the source repo.
    return fs::canonical(fs::current_path() / ".." / "..");
}

fs::path make_temp_project(const std::string& yaml) {
    auto dir = fs::temp_directory_path() / "kepler-test" /
               ("project-" + std::to_string(::testing::UnitTest::GetInstance()->random_seed()) +
                "-" + std::to_string(reinterpret_cast<uintptr_t>(&yaml)));
    fs::create_directories(dir);
    std::ofstream out(dir / "kepler.yaml");
    out << yaml;
    return dir;
}

} // namespace

TEST(ProjectLoader, LoadsTriangleProject) {
    auto p = load_project(repo_root() / "projects" / "triangle");
    ASSERT_TRUE(p.has_value()) << "expected to load projects/triangle/kepler.yaml";
    EXPECT_EQ(p->name, "triangle");
    EXPECT_EQ(p->kepler_version, "0.1.0");
    EXPECT_EQ(p->startup_scene, fs::path("content/scenes/main.scene.yaml"));
    ASSERT_EQ(p->pipelines.size(), 1u);
    EXPECT_EQ(p->pipelines[0].name, "triangle");
    EXPECT_EQ(p->pipelines[0].vertex.entry, "VSMain");
    EXPECT_EQ(p->pipelines[0].fragment.entry, "PSMain");
    EXPECT_EQ(p->pipelines[0].vertex.source, fs::path("content/shaders/triangle.hlsl"));
}

TEST(ProjectLoader, ResolveTurnsRelativeIntoAbsolute) {
    auto p = load_project(repo_root() / "projects" / "triangle");
    ASSERT_TRUE(p.has_value());
    auto resolved = p->resolve(p->pipelines[0].vertex.source);
    EXPECT_TRUE(resolved.is_absolute());
    EXPECT_TRUE(fs::exists(resolved)) << "resolved shader path: " << resolved;
}

TEST(ProjectLoader, MissingFileReturnsNullopt) {
    auto p = load_project("/nonexistent/path/to/project");
    EXPECT_FALSE(p.has_value());
}

TEST(ProjectLoader, MissingNameRejected) {
    auto dir = make_temp_project("description: nope\n");
    EXPECT_FALSE(load_project(dir).has_value());
    fs::remove_all(dir);
}

TEST(ProjectLoader, MalformedShaderRefRejected) {
    auto dir = make_temp_project(R"(
name: bad
render:
  pipelines:
    bad:
      vertex_shader: { source: x.hlsl }
      fragment_shader: { source: x.hlsl, entry: PSMain }
)");
    EXPECT_FALSE(load_project(dir).has_value());
    fs::remove_all(dir);
}

TEST(ProjectLoader, RasterStateDefaultsWhenOmitted) {
    using namespace kepler::project;
    auto dir = make_temp_project(R"(
name: defaults
render:
  pipelines:
    p:
      vertex_shader:   { source: x.hlsl, entry: VSMain }
      fragment_shader: { source: x.hlsl, entry: PSMain }
)");
    auto p = load_project(dir);
    ASSERT_TRUE(p.has_value());
    ASSERT_EQ(p->pipelines.size(), 1u);
    const auto& r = p->pipelines[0].rasterization;
    EXPECT_EQ(r.cull_mode, CullMode::Back);
    EXPECT_EQ(r.front_face, FrontFace::CounterClockwise);
    EXPECT_EQ(r.topology, Topology::TriangleList);
    EXPECT_FALSE(r.depth_clamp);
    EXPECT_FALSE(r.wireframe);
    fs::remove_all(dir);
}

TEST(ProjectLoader, RasterStateParsesYamlOverrides) {
    using namespace kepler::project;
    auto dir = make_temp_project(R"(
name: overrides
render:
  pipelines:
    p:
      vertex_shader:   { source: x.hlsl, entry: VSMain }
      fragment_shader: { source: x.hlsl, entry: PSMain }
      rasterization:
        cull_mode: none
        front_face: cw
        topology: line_list
        wireframe: true
)");
    auto p = load_project(dir);
    ASSERT_TRUE(p.has_value());
    const auto& r = p->pipelines[0].rasterization;
    EXPECT_EQ(r.cull_mode, CullMode::None);
    EXPECT_EQ(r.front_face, FrontFace::Clockwise);
    EXPECT_EQ(r.topology, Topology::LineList);
    EXPECT_TRUE(r.wireframe);
    fs::remove_all(dir);
}

TEST(ProjectLoader, RasterStateUnknownEnumKeepsDefault) {
    using namespace kepler::project;
    auto dir = make_temp_project(R"(
name: bogus_enum
render:
  pipelines:
    p:
      vertex_shader:   { source: x.hlsl, entry: VSMain }
      fragment_shader: { source: x.hlsl, entry: PSMain }
      rasterization:
        cull_mode: bogus
)");
    auto p = load_project(dir);
    ASSERT_TRUE(p.has_value()) << "unknown enum should warn, not fail";
    EXPECT_EQ(p->pipelines[0].rasterization.cull_mode, CullMode::Back);
    fs::remove_all(dir);
}
