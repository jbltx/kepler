#pragma once

#include "kepler/core/uuid.hpp"

#include <filesystem>
#include <optional>
#include <string>
#include <unordered_map>

namespace kepler::assets {

/// Supported asset types.
enum class AssetType {
    Unknown,
    Mesh,
    Texture,
    Material,
    Scene,
    Prefab,
    Script,
    Audio,
    Animation,
    Shader
};

/// Return a human-readable label for an asset type.
[[nodiscard]] const char* asset_type_name(AssetType type);

/// Metadata for a single managed asset.
struct AssetMeta {
    UUID id;
    std::string name;
    AssetType type = AssetType::Unknown;
    std::filesystem::path source_path;
    std::string content_hash;
};

/// Manages the lifecycle of project assets.
/// Backed by a content-addressable store (hash-based) with YAML metadata.
class AssetManager {
public:
    /// Register a new asset. Returns its generated UUID.
    UUID register_asset(const std::string& name, AssetType type,
                        const std::filesystem::path& source_path);

    /// Look up an asset by its UUID.
    [[nodiscard]] std::optional<AssetMeta> find(const UUID& id) const;

    /// Remove an asset from the registry.
    bool remove(const UUID& id);

    /// Total number of registered assets.
    [[nodiscard]] std::size_t count() const { return registry_.size(); }

private:
    std::unordered_map<UUID, AssetMeta> registry_;
};

} // namespace kepler::assets
