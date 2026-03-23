#pragma once

#include "kepler/core/types.hpp"
#include "kepler/core/uuid.hpp"
#include "kepler/core/math.hpp"

#include <optional>
#include <unordered_map>
#include <vector>

namespace kepler::net {

struct InputRecord {
    u32 tick = 0;
    u32 input_flags = 0;
    Vec3 move_direction{0};
    f32 timestamp = 0.0f;
};

class PredictionManager {
public:
    void record_input(u32 tick, const InputRecord& input);
    std::optional<InputRecord> get_input(u32 tick) const;
    void store_prediction(const UUID& entity_id, u32 tick, const Transform& predicted);
    bool confirm_state(const UUID& entity_id, u32 tick,
                       const Transform& server_state, f32 tolerance = 0.01f);
    u32 unconfirmed_ticks(const UUID& entity_id) const;
    void discard_before(u32 tick);
    std::optional<u32> last_confirmed_tick(const UUID& entity_id) const;
    std::size_t input_count() const { return inputs_.size(); }

private:
    std::unordered_map<u32, InputRecord> inputs_;
    std::unordered_map<UUID, std::vector<std::pair<u32, Transform>>> predictions_;
    std::unordered_map<UUID, u32> confirmed_ticks_;
};

} // namespace kepler::net
