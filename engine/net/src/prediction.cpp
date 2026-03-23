#include "kepler/net/prediction.hpp"

#include <cmath>
#include <algorithm>

namespace kepler::net {

void PredictionManager::record_input(u32 tick, const InputRecord& input) {
    inputs_[tick] = input;
}

std::optional<InputRecord> PredictionManager::get_input(u32 tick) const {
    auto it = inputs_.find(tick);
    if (it == inputs_.end()) return std::nullopt;
    return it->second;
}

void PredictionManager::store_prediction(const UUID& entity_id, u32 tick,
                                         const Transform& predicted) {
    predictions_[entity_id].emplace_back(tick, predicted);
}

bool PredictionManager::confirm_state(const UUID& entity_id, u32 tick,
                                      const Transform& server_state, f32 tolerance) {
    confirmed_ticks_[entity_id] = tick;

    // Find our prediction for this tick
    auto it = predictions_.find(entity_id);
    if (it == predictions_.end()) return false;

    for (auto& [t, pred] : it->second) {
        if (t == tick) {
            f32 dist = glm::length(pred.position - server_state.position);
            // Remove confirmed and older predictions
            auto& vec = it->second;
            vec.erase(std::remove_if(vec.begin(), vec.end(),
                [tick](const auto& p) { return p.first <= tick; }), vec.end());
            return dist <= tolerance;
        }
    }
    return false;
}

u32 PredictionManager::unconfirmed_ticks(const UUID& entity_id) const {
    auto pred_it = predictions_.find(entity_id);
    if (pred_it == predictions_.end()) return 0;
    return static_cast<u32>(pred_it->second.size());
}

void PredictionManager::discard_before(u32 tick) {
    for (auto it = inputs_.begin(); it != inputs_.end(); ) {
        if (it->first < tick) it = inputs_.erase(it);
        else ++it;
    }
}

std::optional<u32> PredictionManager::last_confirmed_tick(const UUID& entity_id) const {
    auto it = confirmed_ticks_.find(entity_id);
    if (it == confirmed_ticks_.end()) return std::nullopt;
    return it->second;
}

} // namespace kepler::net
