#include <gtest/gtest.h>
#include "kepler/ugas/ability.hpp"

TEST(Ability, DefaultCanActivate) {
    kepler::ugas::Ability ability;
    ability.name = "Fireball";
    ability.cooldown_duration = 2.0f;

    EXPECT_TRUE(ability.can_activate());
}

TEST(Ability, ActivateAndCooldown) {
    kepler::ugas::Ability ability;
    ability.name = "Slash";
    ability.cooldown_duration = 1.0f;

    ability.activate();
    EXPECT_EQ(ability.phase, kepler::ugas::AbilityPhase::Active);
    EXPECT_FALSE(ability.can_activate());

    // Tick once: Active -> Cooldown
    ability.tick(0.0f);
    EXPECT_EQ(ability.phase, kepler::ugas::AbilityPhase::Cooldown);

    // Tick through cooldown
    ability.tick(0.5f);
    EXPECT_EQ(ability.phase, kepler::ugas::AbilityPhase::Cooldown);

    ability.tick(0.6f);
    EXPECT_EQ(ability.phase, kepler::ugas::AbilityPhase::Inactive);
    EXPECT_TRUE(ability.can_activate());
}

TEST(Ability, CannotActivateDuringCooldown) {
    kepler::ugas::Ability ability;
    ability.name = "Heal";
    ability.cooldown_duration = 5.0f;

    ability.activate();
    ability.tick(0.0f); // -> Cooldown
    EXPECT_FALSE(ability.can_activate());
}

TEST(Effect, IsExpired) {
    kepler::ugas::Effect effect;
    effect.name = "Burn";
    effect.duration_policy = kepler::ugas::DurationPolicy::Duration;
    effect.duration = 3.0f;

    effect.elapsed = 2.0f;
    EXPECT_FALSE(effect.is_expired());

    effect.elapsed = 3.0f;
    EXPECT_TRUE(effect.is_expired());
}

TEST(Effect, InstantNeverExpires) {
    kepler::ugas::Effect effect;
    effect.duration_policy = kepler::ugas::DurationPolicy::Instant;
    effect.elapsed = 999.0f;
    EXPECT_FALSE(effect.is_expired());
}
