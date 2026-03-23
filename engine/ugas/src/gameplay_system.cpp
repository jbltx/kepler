#include "kepler/ugas/gameplay_system.hpp"

#include <algorithm>

namespace kepler::ugas {

bool EffectProcessor::apply_effect(const Effect& effect, AttributeSet& attributes) {
    bool all_ok = true;
    for (const auto& mod : effect.modifiers) {
        switch (mod.op) {
            case ModifierOp::Add: {
                if (!attributes.modify(mod.attribute_name, mod.value)) {
                    all_ok = false;
                }
                break;
            }
            case ModifierOp::Multiply: {
                auto attr = attributes.get(mod.attribute_name);
                if (!attr.has_value()) {
                    all_ok = false;
                    break;
                }
                attributes.set_value(mod.attribute_name, attr->current_value * mod.value);
                break;
            }
            case ModifierOp::Override: {
                if (!attributes.set_value(mod.attribute_name, mod.value)) {
                    all_ok = false;
                }
                break;
            }
        }
    }
    return all_ok;
}

void EffectProcessor::reset_to_base(AttributeSet& attributes) {
    attributes.reset_to_base();
}

// ---------------------------------------------------------------------------
// GameplaySystem
// ---------------------------------------------------------------------------

void GameplaySystem::tick(AttributeSetComponent& attrs,
                          ActiveEffectsComponent& effects,
                          AbilitySetComponent& abilities,
                          f32 delta_time) {
    // 1. Advance elapsed time on duration-based effects.
    for (auto& effect : effects.effects) {
        if (effect.duration_policy == DurationPolicy::Duration) {
            effect.elapsed += delta_time;
        }
    }

    // 2. Remove expired effects.
    effects.effects.erase(
        std::remove_if(effects.effects.begin(), effects.effects.end(),
                        [](const Effect& e) { return e.is_expired(); }),
        effects.effects.end());

    // 3. Reset attributes to base values.
    EffectProcessor::reset_to_base(attrs.attributes);

    // 4. Re-apply all active effects.
    for (const auto& effect : effects.effects) {
        EffectProcessor::apply_effect(effect, attrs.attributes);
    }

    // 5. Tick all abilities.
    for (auto& ability : abilities.abilities) {
        ability.tick(delta_time);
    }
}

void GameplaySystem::apply_effect(ActiveEffectsComponent& effects_comp,
                                   AttributeSetComponent& attrs_comp,
                                   const Effect& effect) {
    if (effect.duration_policy == DurationPolicy::Instant) {
        // Instant effects are applied once and not stored.
        EffectProcessor::apply_effect(effect, attrs_comp.attributes);
    } else {
        // Duration / Infinite effects are stored for per-tick reapplication.
        effects_comp.effects.push_back(effect);
    }
}

bool GameplaySystem::activate_ability(const std::string& ability_name,
                                       AbilitySetComponent& abilities_comp,
                                       ActiveEffectsComponent& effects_comp,
                                       AttributeSetComponent& attrs_comp) {
    for (auto& ability : abilities_comp.abilities) {
        if (ability.name == ability_name && ability.can_activate()) {
            // Check blocked-by tags.
            bool blocked = false;
            for (const auto& tag : ability.blocked_by_tags) {
                if (has_effect_tag(effects_comp, tag)) {
                    blocked = true;
                    break;
                }
            }
            if (blocked) return false;

            // Check required tags.
            for (const auto& tag : ability.required_tags) {
                if (!has_effect_tag(effects_comp, tag)) {
                    return false;
                }
            }

            ability.activate();

            // Apply all effects from the ability.
            for (const auto& effect : ability.effects) {
                apply_effect(effects_comp, attrs_comp, effect);
            }
            return true;
        }
    }
    return false;
}

bool GameplaySystem::has_effect_tag(const ActiveEffectsComponent& effects_comp,
                                    const std::string& tag) {
    for (const auto& effect : effects_comp.effects) {
        for (const auto& t : effect.tags) {
            if (t == tag) return true;
        }
    }
    return false;
}

} // namespace kepler::ugas
