#include <gtest/gtest.h>

#include "kepler/assets/asset_serializer.hpp"
#include "kepler/core/uuid.hpp"

#include <filesystem>
#include <fstream>

using namespace kepler;
using namespace kepler::assets;

TEST(AssetSerializer, ToYamlProducesValidYAML) {
    AssetMeta meta;
    meta.id = UUID::generate();
    meta.name = "test_mesh";
    meta.type = AssetType::Mesh;
    meta.source_path = "models/hero.obj";
    meta.content_hash = "abc123";

    auto yaml = AssetSerializer::to_yaml(meta);

    EXPECT_FALSE(yaml.empty());
    EXPECT_NE(yaml.find("test_mesh"), std::string::npos);
    EXPECT_NE(yaml.find("Mesh"), std::string::npos);
    EXPECT_NE(yaml.find("models/hero.obj"), std::string::npos);
    EXPECT_NE(yaml.find("abc123"), std::string::npos);
}

TEST(AssetSerializer, FromYamlParsesCorrectly) {
    auto id = UUID::generate();
    std::string yaml =
        "id: \"" + id.to_string() + "\"\n"
        "name: \"my_texture\"\n"
        "type: \"Texture\"\n"
        "source_path: \"textures/wall.png\"\n"
        "content_hash: \"deadbeef\"\n";

    auto meta = AssetSerializer::from_yaml(yaml);

    EXPECT_EQ(meta.id, id);
    EXPECT_EQ(meta.name, "my_texture");
    EXPECT_EQ(meta.type, AssetType::Texture);
    EXPECT_EQ(meta.source_path, "textures/wall.png");
    EXPECT_EQ(meta.content_hash, "deadbeef");
}

TEST(AssetSerializer, RoundTrip) {
    AssetMeta original;
    original.id = UUID::generate();
    original.name = "round_trip_asset";
    original.type = AssetType::Material;
    original.source_path = "materials/gold.mat";
    original.content_hash = "cafebabe12345678";

    auto yaml = AssetSerializer::to_yaml(original);
    auto restored = AssetSerializer::from_yaml(yaml);

    EXPECT_EQ(restored.id, original.id);
    EXPECT_EQ(restored.name, original.name);
    EXPECT_EQ(restored.type, original.type);
    EXPECT_EQ(restored.source_path, original.source_path);
    EXPECT_EQ(restored.content_hash, original.content_hash);
}

TEST(AssetSerializer, SaveAndLoadFile) {
    AssetMeta meta;
    meta.id = UUID::generate();
    meta.name = "file_test";
    meta.type = AssetType::Scene;
    meta.source_path = "scenes/level1.scene";
    meta.content_hash = "filehashabc";

    auto tmp_path = std::filesystem::temp_directory_path() / "kepler_test_asset.yaml";

    ASSERT_TRUE(AssetSerializer::save_to_file(meta, tmp_path));

    auto loaded = AssetSerializer::load_from_file(tmp_path);
    ASSERT_TRUE(loaded.has_value());

    EXPECT_EQ(loaded->id, meta.id);
    EXPECT_EQ(loaded->name, meta.name);
    EXPECT_EQ(loaded->type, meta.type);
    EXPECT_EQ(loaded->source_path, meta.source_path);
    EXPECT_EQ(loaded->content_hash, meta.content_hash);

    std::filesystem::remove(tmp_path);
}

TEST(AssetSerializer, LoadFromNonexistentFileReturnsNullopt) {
    auto result = AssetSerializer::load_from_file("/tmp/kepler_nonexistent_file.yaml");
    EXPECT_FALSE(result.has_value());
}
