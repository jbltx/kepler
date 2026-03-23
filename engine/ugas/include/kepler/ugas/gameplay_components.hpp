#pragma once

#include "kepler/ugas/attribute.hpp"
#include "kepler/ugas/effect.hpp"
#include "kepler/ugas/ability.hpp"

#include <vector>

namespace kepler::ugas {

/// Component: holds an entity's attribute set.
struct AttributeSetComponent {
    AttributeSet attributes;
};

/// Component: holds active effects on an entity.
struct ActiveEffectsComponent {
    std::vector<Effect> effects;
};

/// Component: holds abilities available to an entity.
struct AbilitySetComponent {
    std::vector<Ability> abilities;
};

/// Tag: marks an entity as a UGAS gameplay entity.
struct GameplayEntity {};

} // namespace kepler::ugas
