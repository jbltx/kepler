#include "kepler/ugas/ability.hpp"

namespace kepler::ugas {

bool Ability::can_activate() const {
    return phase == AbilityPhase::Inactive && cooldown_remaining <= 0.0f;
}

void Ability::activate() {
    if (!can_activate()) return;
    phase = AbilityPhase::Active;
    cooldown_remaining = cooldown_duration;
}

void Ability::tick(f32 dt) {
    if (phase == AbilityPhase::Active) {
        // For this foundation, abilities transition to cooldown immediately.
        phase = AbilityPhase::Cooldown;
    }

    if (phase == AbilityPhase::Cooldown) {
        cooldown_remaining -= dt;
        if (cooldown_remaining <= 0.0f) {
            cooldown_remaining = 0.0f;
            phase = AbilityPhase::Inactive;
        }
    }
}

} // namespace kepler::ugas
