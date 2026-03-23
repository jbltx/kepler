#include "kepler/assets/asset_serializer.hpp"

#include <yaml-cpp/yaml.h>

#include <fstream>
#include <sstream>

namespace kepler::assets {

namespace {

AssetType asset_type_from_name(const std::string& name) {
    if (name == "Mesh")      return AssetType::Mesh;
    if (name == "Texture")   return AssetType::Texture;
    if (name == "Material")  return AssetType::Material;
    if (name == "Scene")     return AssetType::Scene;
    if (name == "Prefab")    return AssetType::Prefab;
    if (name == "Script")    return AssetType::Script;
    if (name == "Audio")     return AssetType::Audio;
    if (name == "Animation") return AssetType::Animation;
    if (name == "Shader")    return AssetType::Shader;
    return AssetType::Unknown;
}

} // namespace

std::string AssetSerializer::to_yaml(const AssetMeta& meta) {
    YAML::Emitter out;
    out << YAML::BeginMap;
    out << YAML::Key << "id" << YAML::Value << meta.id.to_string();
    out << YAML::Key << "name" << YAML::Value << meta.name;
    out << YAML::Key << "type" << YAML::Value << asset_type_name(meta.type);
    out << YAML::Key << "source_path" << YAML::Value << meta.source_path.string();
    out << YAML::Key << "content_hash" << YAML::Value << meta.content_hash;
    out << YAML::EndMap;
    return out.c_str();
}

AssetMeta AssetSerializer::from_yaml(const std::string& yaml_str) {
    YAML::Node node = YAML::Load(yaml_str);
    AssetMeta meta;
    meta.id = UUID::from_string(node["id"].as<std::string>());
    meta.name = node["name"].as<std::string>();
    meta.type = asset_type_from_name(node["type"].as<std::string>());
    meta.source_path = node["source_path"].as<std::string>();
    meta.content_hash = node["content_hash"].as<std::string>();
    return meta;
}

bool AssetSerializer::save_to_file(const AssetMeta& meta, const std::filesystem::path& path) {
    std::ofstream file(path);
    if (!file) {
        return false;
    }
    file << to_yaml(meta);
    return file.good();
}

std::optional<AssetMeta> AssetSerializer::load_from_file(const std::filesystem::path& path) {
    std::ifstream file(path);
    if (!file) {
        return std::nullopt;
    }
    std::string contents((std::istreambuf_iterator<char>(file)),
                         std::istreambuf_iterator<char>());
    try {
        return from_yaml(contents);
    } catch (...) {
        return std::nullopt;
    }
}

} // namespace kepler::assets
