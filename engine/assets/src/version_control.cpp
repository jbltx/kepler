#include "kepler/assets/version_control.hpp"

namespace kepler::assets {

u32 VersionTracker::commit(const UUID& asset_id, const std::string& content_hash,
                            const std::string& message) {
    auto& versions = versions_[asset_id];
    AssetVersion version;
    version.version_number = static_cast<u32>(versions.size()) + 1;
    version.content_hash = content_hash;
    version.message = message;
    version.timestamp = std::chrono::system_clock::now();
    versions.push_back(std::move(version));
    return versions.back().version_number;
}

std::optional<u32> VersionTracker::latest_version(const UUID& asset_id) const {
    auto it = versions_.find(asset_id);
    if (it == versions_.end() || it->second.empty()) {
        return std::nullopt;
    }
    return it->second.back().version_number;
}

std::vector<AssetVersion> VersionTracker::history(const UUID& asset_id) const {
    auto it = versions_.find(asset_id);
    if (it == versions_.end()) {
        return {};
    }
    return it->second;
}

std::optional<AssetVersion> VersionTracker::get_version(const UUID& asset_id, u32 version) const {
    auto it = versions_.find(asset_id);
    if (it == versions_.end()) {
        return std::nullopt;
    }
    for (const auto& v : it->second) {
        if (v.version_number == version) {
            return v;
        }
    }
    return std::nullopt;
}

std::size_t VersionTracker::tracked_asset_count() const {
    return versions_.size();
}

} // namespace kepler::assets
