#include "kepler/net/snapshot.hpp"

#include <algorithm>

namespace kepler::net {

void SnapshotManager::store(const Snapshot& snapshot) {
    history_.push_back(snapshot);
    if (history_.size() > max_history_) {
        history_.erase(history_.begin());
    }
}

std::optional<Snapshot> SnapshotManager::latest() const {
    if (history_.empty()) return std::nullopt;
    return history_.back();
}

std::optional<Snapshot> SnapshotManager::get(u32 tick) const {
    for (auto& s : history_) {
        if (s.tick == tick) return s;
    }
    return std::nullopt;
}

std::optional<SnapshotDelta> SnapshotManager::compute_delta(u32 from_tick, u32 to_tick) const {
    auto from_snap = get(from_tick);
    auto to_snap = get(to_tick);
    if (!from_snap || !to_snap) return std::nullopt;

    SnapshotDelta delta;
    delta.from_tick = from_tick;
    delta.to_tick = to_tick;

    // Build a map of the "from" snapshot
    std::unordered_map<UUID, const EntityState*> from_map;
    for (auto& e : from_snap->entities) from_map[e.entity_id] = &e;

    // Find changed and new entities
    for (auto& e : to_snap->entities) {
        auto it = from_map.find(e.entity_id);
        if (it == from_map.end()) {
            delta.changed.push_back(e); // new entity
        } else {
            auto& old = *it->second;
            if (e.transform.position != old.transform.position ||
                e.transform.scale != old.transform.scale ||
                e.is_alive != old.is_alive) {
                delta.changed.push_back(e);
            }
        }
    }

    // Find destroyed entities
    std::unordered_map<UUID, bool> to_map;
    for (auto& e : to_snap->entities) to_map[e.entity_id] = true;
    for (auto& e : from_snap->entities) {
        if (to_map.find(e.entity_id) == to_map.end()) {
            delta.destroyed.push_back(e.entity_id);
        }
    }

    return delta;
}

Snapshot SnapshotManager::apply_delta(const Snapshot& base, const SnapshotDelta& delta) {
    Snapshot result;
    result.tick = delta.to_tick;
    result.timestamp = base.timestamp;

    // Start with base entities, excluding destroyed ones
    std::unordered_map<UUID, bool> destroyed_set;
    for (auto& id : delta.destroyed) destroyed_set[id] = true;

    std::unordered_map<UUID, EntityState> entity_map;
    for (auto& e : base.entities) {
        if (destroyed_set.find(e.entity_id) == destroyed_set.end()) {
            entity_map[e.entity_id] = e;
        }
    }

    // Apply changes
    for (auto& e : delta.changed) {
        entity_map[e.entity_id] = e;
    }

    for (auto& [id, state] : entity_map) {
        result.entities.push_back(state);
    }

    return result;
}

} // namespace kepler::net
