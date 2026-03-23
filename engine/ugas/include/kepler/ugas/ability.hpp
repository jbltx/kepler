#pragma once

#include "kepler/ugas/attribute.hpp"
#include "kepler/ugas/effect.hpp"

#include <string>
#include <vector>
#include <functional>

namespace kepler::ugas {

/// When an ability may be activated.
enum class AbilityTrigger {
    OnInput,     // player presses a button
    OnEvent,     // an external game event fires
    Passive      // always active
};

/// The current phase of an ability's lifecycle.
enum class AbilityPhase {
    Inactive,
    Activating,
    Active,
    Cooldown
};

/// A gameplay ability that can apply effects and check attribute requirements.
struct Ability {
    std::string name;
    AbilityTrigger trigger = AbilityTrigger::OnInput;
    AbilityPhase phase = AbilityPhase::Inactive;

    f32 cooldown_duration = 0.0f;
    f32 cooldown_remaining = 0.0f;

    /// Tags required on the owning entity for this ability to be usable.
    std::vector<std::string> required_tags;

    /// Tags that block this ability when present on the owner.
    std::vector<std::string> blocked_by_tags;

    /// Effects applied when the ability activates.
    std::vector<Effect> effects;

    /// Check if the ability can be activated (not on cooldown and correct phase).
    [[nodiscard]] bool can_activate() const;

    /// Transition to the Active phase and reset cooldown.
    void activate();

    /// Advance cooldown timers by `dt` seconds.
    void tick(f32 dt);
};

} // namespace kepler::ugas
