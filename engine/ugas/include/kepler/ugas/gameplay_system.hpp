#pragma once

#include "kepler/ugas/gameplay_components.hpp"
#include "kepler/ugas/attribute.hpp"
#include "kepler/ugas/effect.hpp"

#include <string>

namespace kepler::ugas {

/// Applies a single effect's modifiers to an attribute set.
class EffectProcessor {
public:
    /// Apply all modifiers from an effect to the attribute set.
    /// Returns false if any modifier references a non-existent attribute.
    static bool apply_effect(const Effect& effect, AttributeSet& attributes);

    /// Reset attributes to base values before re-applying active effects.
    static void reset_to_base(AttributeSet& attributes);
};

/// Manages the UGAS gameplay loop for a single entity.
class GameplaySystem {
public:
    /// Process one tick: advance effect timers, remove expired effects,
    /// reset attributes to base, re-apply all active effects, tick abilities.
    static void tick(AttributeSetComponent& attrs,
                     ActiveEffectsComponent& effects,
                     AbilitySetComponent& abilities,
                     f32 delta_time);

    /// Apply an effect to an entity.
    static void apply_effect(ActiveEffectsComponent& effects_comp,
                             AttributeSetComponent& attrs_comp,
                             const Effect& effect);

    /// Try to activate an ability by name. If successful, applies its effects.
    static bool activate_ability(const std::string& ability_name,
                                 AbilitySetComponent& abilities_comp,
                                 ActiveEffectsComponent& effects_comp,
                                 AttributeSetComponent& attrs_comp);

    /// Check if an entity has a specific tag from any active effect.
    static bool has_effect_tag(const ActiveEffectsComponent& effects_comp,
                               const std::string& tag);
};

} // namespace kepler::ugas
