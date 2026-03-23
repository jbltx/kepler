#pragma once

#include "kepler/core/types.hpp"

#include <string>
#include <vector>

namespace kepler::ugas {

/// How an effect modifier is applied to an attribute.
enum class ModifierOp {
    Add,       // current += value
    Multiply,  // current *= value
    Override   // current  = value
};

/// A single modifier within an effect.
struct Modifier {
    std::string attribute_name;
    ModifierOp op = ModifierOp::Add;
    f32 value = 0.0f;
};

/// Duration policy for an effect.
enum class DurationPolicy {
    Instant,   // applied once immediately
    Duration,  // active for a set time
    Infinite   // active until removed
};

/// A gameplay effect that modifies one or more attributes.
struct Effect {
    std::string name;
    DurationPolicy duration_policy = DurationPolicy::Instant;
    f32 duration = 0.0f;     // seconds; only meaningful for Duration policy
    f32 elapsed = 0.0f;

    std::vector<Modifier> modifiers;
    std::vector<std::string> tags;

    /// True when a duration-based effect has expired.
    [[nodiscard]] bool is_expired() const {
        return duration_policy == DurationPolicy::Duration && elapsed >= duration;
    }
};

} // namespace kepler::ugas
