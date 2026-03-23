#include "kepler/assets/asset_lock.hpp"

#include <algorithm>

namespace kepler::assets {

bool LockInfo::is_expired() const {
    auto now = std::chrono::steady_clock::now();
    return (now - acquired_at) >= lease_duration;
}

bool LockManager::acquire(const UUID& asset_id, const std::string& owner,
                           std::chrono::seconds lease) {
    auto it = locks_.find(asset_id);
    if (it != locks_.end()) {
        if (!it->second.is_expired()) {
            return false;
        }
        locks_.erase(it);
    }

    LockInfo info;
    info.asset_id = asset_id;
    info.owner = owner;
    info.acquired_at = std::chrono::steady_clock::now();
    info.lease_duration = lease;
    locks_.emplace(asset_id, std::move(info));
    return true;
}

bool LockManager::release(const UUID& asset_id, const std::string& owner) {
    auto it = locks_.find(asset_id);
    if (it == locks_.end()) {
        return false;
    }
    if (it->second.owner != owner) {
        return false;
    }
    locks_.erase(it);
    return true;
}

void LockManager::force_release(const UUID& asset_id) {
    locks_.erase(asset_id);
}

bool LockManager::is_locked(const UUID& asset_id) const {
    auto it = locks_.find(asset_id);
    if (it == locks_.end()) {
        return false;
    }
    return !it->second.is_expired();
}

std::optional<LockInfo> LockManager::get_lock(const UUID& asset_id) const {
    auto it = locks_.find(asset_id);
    if (it == locks_.end()) {
        return std::nullopt;
    }
    return it->second;
}

void LockManager::cleanup_expired() {
    for (auto it = locks_.begin(); it != locks_.end();) {
        if (it->second.is_expired()) {
            it = locks_.erase(it);
        } else {
            ++it;
        }
    }
}

std::size_t LockManager::active_lock_count() const {
    std::size_t count = 0;
    for (const auto& [id, info] : locks_) {
        if (!info.is_expired()) {
            ++count;
        }
    }
    return count;
}

} // namespace kepler::assets
