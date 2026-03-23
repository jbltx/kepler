#pragma once

#include "kepler/core/types.hpp"
#include "kepler/core/uuid.hpp"

#include <chrono>
#include <optional>
#include <string>
#include <unordered_map>
#include <vector>

namespace kepler::assets {

/// A single recorded version of an asset.
struct AssetVersion {
    u32 version_number = 0;
    std::string content_hash;
    std::string message;
    std::chrono::system_clock::time_point timestamp;
};

/// Tracks version history for individual assets.
class VersionTracker {
public:
    /// Record a new version for an asset. Returns the new version number.
    u32 commit(const UUID& asset_id, const std::string& content_hash,
               const std::string& message);

    /// Get the latest version number for an asset.
    [[nodiscard]] std::optional<u32> latest_version(const UUID& asset_id) const;

    /// Get version history for an asset.
    [[nodiscard]] std::vector<AssetVersion> history(const UUID& asset_id) const;

    /// Get a specific version.
    [[nodiscard]] std::optional<AssetVersion> get_version(const UUID& asset_id, u32 version) const;

    /// Get the number of tracked assets.
    [[nodiscard]] std::size_t tracked_asset_count() const;

private:
    std::unordered_map<UUID, std::vector<AssetVersion>> versions_;
};

} // namespace kepler::assets
