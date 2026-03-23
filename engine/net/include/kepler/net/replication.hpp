#pragma once

#include "kepler/core/types.hpp"
#include "kepler/core/uuid.hpp"

#include <optional>
#include <unordered_map>
#include <vector>

namespace kepler::net {

enum class ReplicationPriority : u8 {
    Low = 0,
    Normal = 1,
    High = 2,
    Critical = 3
};

struct ReplicationConfig {
    UUID entity_id;
    ReplicationPriority priority = ReplicationPriority::Normal;
    f32 update_frequency = 20.0f;
    bool interpolate = true;
    bool predict = false;
};

class ReplicationManager {
public:
    void register_entity(const ReplicationConfig& config);
    void unregister_entity(const UUID& entity_id);
    bool is_replicated(const UUID& entity_id) const;
    std::optional<ReplicationConfig> get_config(const UUID& entity_id) const;
    std::vector<UUID> replicated_entities() const;
    std::vector<UUID> entities_due_for_update(f32 current_time) const;
    std::size_t entity_count() const { return configs_.size(); }

private:
    std::unordered_map<UUID, ReplicationConfig> configs_;
    mutable std::unordered_map<UUID, f32> last_update_time_;
};

} // namespace kepler::net
