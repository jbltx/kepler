#pragma once

#include "kepler/core/uuid.hpp"

#include <chrono>
#include <optional>
#include <string>
#include <unordered_map>

namespace kepler::assets {

/// Information about a pessimistic lock held on an asset.
struct LockInfo {
    UUID asset_id;
    std::string owner;
    std::chrono::steady_clock::time_point acquired_at;
    std::chrono::seconds lease_duration{60};

    [[nodiscard]] bool is_expired() const;
};

/// Manages pessimistic locks on assets for collaborative editing.
class LockManager {
public:
    /// Try to acquire a lock. Returns true if successful.
    bool acquire(const UUID& asset_id, const std::string& owner,
                 std::chrono::seconds lease = std::chrono::seconds{60});

    /// Release a lock. Only the owner can release (returns false otherwise).
    bool release(const UUID& asset_id, const std::string& owner);

    /// Force-release a lock (admin operation).
    void force_release(const UUID& asset_id);

    /// Check if an asset is locked.
    [[nodiscard]] bool is_locked(const UUID& asset_id) const;

    /// Get lock info for an asset.
    [[nodiscard]] std::optional<LockInfo> get_lock(const UUID& asset_id) const;

    /// Remove all expired locks.
    void cleanup_expired();

    /// Get count of active (non-expired) locks.
    [[nodiscard]] std::size_t active_lock_count() const;

private:
    std::unordered_map<UUID, LockInfo> locks_;
};

} // namespace kepler::assets
