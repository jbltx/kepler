#include "kepler/net/replication.hpp"

namespace kepler::net {

void ReplicationManager::register_entity(const ReplicationConfig& config) {
    configs_[config.entity_id] = config;
    last_update_time_[config.entity_id] = 0.0f;
}

void ReplicationManager::unregister_entity(const UUID& entity_id) {
    configs_.erase(entity_id);
    last_update_time_.erase(entity_id);
}

bool ReplicationManager::is_replicated(const UUID& entity_id) const {
    return configs_.find(entity_id) != configs_.end();
}

std::optional<ReplicationConfig> ReplicationManager::get_config(const UUID& entity_id) const {
    auto it = configs_.find(entity_id);
    if (it == configs_.end()) return std::nullopt;
    return it->second;
}

std::vector<UUID> ReplicationManager::replicated_entities() const {
    std::vector<UUID> result;
    result.reserve(configs_.size());
    for (auto& [id, _] : configs_) result.push_back(id);
    return result;
}

std::vector<UUID> ReplicationManager::entities_due_for_update(f32 current_time) const {
    std::vector<UUID> result;
    for (auto& [id, config] : configs_) {
        f32 interval = 1.0f / config.update_frequency;
        f32 last = last_update_time_[id];
        if (current_time - last >= interval) {
            result.push_back(id);
            last_update_time_[id] = current_time;
        }
    }
    return result;
}

} // namespace kepler::net
