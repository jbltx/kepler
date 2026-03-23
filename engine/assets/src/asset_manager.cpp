#include "kepler/assets/asset_manager.hpp"
#include "kepler/core/log.hpp"

namespace kepler::assets {

const char* asset_type_name(AssetType type) {
    switch (type) {
        case AssetType::Mesh:      return "Mesh";
        case AssetType::Texture:   return "Texture";
        case AssetType::Material:  return "Material";
        case AssetType::Scene:     return "Scene";
        case AssetType::Prefab:    return "Prefab";
        case AssetType::Script:    return "Script";
        case AssetType::Audio:     return "Audio";
        case AssetType::Animation: return "Animation";
        case AssetType::Shader:    return "Shader";
        default:                   return "Unknown";
    }
}

UUID AssetManager::register_asset(const std::string& name, AssetType type,
                                  const std::filesystem::path& source_path) {
    AssetMeta meta;
    meta.id = UUID::generate();
    meta.name = name;
    meta.type = type;
    meta.source_path = source_path;

    UUID id = meta.id;
    registry_.emplace(id, std::move(meta));

    Log::write(LogLevel::Info, "Assets",
        std::string("Registered asset '") + name + "' (" + asset_type_name(type) + ") " + id.to_string());
    return id;
}

std::optional<AssetMeta> AssetManager::find(const UUID& id) const {
    auto it = registry_.find(id);
    if (it == registry_.end()) return std::nullopt;
    return it->second;
}

bool AssetManager::remove(const UUID& id) {
    return registry_.erase(id) > 0;
}

} // namespace kepler::assets
