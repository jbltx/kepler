#pragma once

#include "kepler/assets/asset_manager.hpp"

#include <filesystem>
#include <optional>
#include <string>

namespace kepler::assets {

/// Serializes and deserializes AssetMeta to/from YAML strings and files.
class AssetSerializer {
public:
    /// Serialize an AssetMeta to a YAML string.
    static std::string to_yaml(const AssetMeta& meta);

    /// Deserialize an AssetMeta from a YAML string.
    static AssetMeta from_yaml(const std::string& yaml_str);

    /// Write AssetMeta to a YAML file.
    static bool save_to_file(const AssetMeta& meta, const std::filesystem::path& path);

    /// Read AssetMeta from a YAML file.
    static std::optional<AssetMeta> load_from_file(const std::filesystem::path& path);
};

} // namespace kepler::assets
