#pragma once

#include "kepler/core/types.hpp"
#include "kepler/core/uuid.hpp"
#include "kepler/core/math.hpp"

#include <optional>
#include <unordered_map>
#include <vector>

namespace kepler::net {

struct EntityState {
    UUID entity_id;
    Transform transform;
    bool is_alive = true;
};

struct Snapshot {
    u32 tick = 0;
    f32 timestamp = 0.0f;
    std::vector<EntityState> entities;
};

struct SnapshotDelta {
    u32 from_tick = 0;
    u32 to_tick = 0;
    std::vector<EntityState> changed;
    std::vector<UUID> destroyed;
};

class SnapshotManager {
public:
    void store(const Snapshot& snapshot);
    std::optional<Snapshot> latest() const;
    std::optional<Snapshot> get(u32 tick) const;
    std::optional<SnapshotDelta> compute_delta(u32 from_tick, u32 to_tick) const;
    static Snapshot apply_delta(const Snapshot& base, const SnapshotDelta& delta);
    void set_history_size(u32 size) { max_history_ = size; }
    u32 snapshot_count() const { return static_cast<u32>(history_.size()); }

private:
    std::vector<Snapshot> history_;
    u32 max_history_ = 64;
};

} // namespace kepler::net
