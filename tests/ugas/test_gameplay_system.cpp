#include <gtest/gtest.h>
#include "kepler/ugas/gameplay_system.hpp"

using namespace kepler::ugas;

// ---------------------------------------------------------------------------
// EffectProcessor tests
// ---------------------------------------------------------------------------

TEST(EffectProcessor, ApplyAddModifier) {
    AttributeSet set("Stats");
    set.add({"Health", 100.0f, 100.0f, 0.0f, 200.0f});

    Effect effect;
    effect.name = "Damage";
    effect.modifiers.push_back({"Health", ModifierOp::Add, -25.0f});

    EXPECT_TRUE(EffectProcessor::apply_effect(effect, set));
    EXPECT_NEAR(set.get("Health")->current_value, 75.0f, 1e-6f);
}

TEST(EffectProcessor, ApplyMultiplyModifier) {
    AttributeSet set("Stats");
    set.add({"Health", 100.0f, 100.0f, 0.0f, 200.0f});

    Effect effect;
    effect.name = "Boost";
    effect.modifiers.push_back({"Health", ModifierOp::Multiply, 1.5f});

    EXPECT_TRUE(EffectProcessor::apply_effect(effect, set));
    EXPECT_NEAR(set.get("Health")->current_value, 150.0f, 1e-6f);
}

TEST(EffectProcessor, ApplyOverrideModifier) {
    AttributeSet set("Stats");
    set.add({"Health", 100.0f, 100.0f, 0.0f, 200.0f});

    Effect effect;
    effect.name = "SetHP";
    effect.modifiers.push_back({"Health", ModifierOp::Override, 42.0f});

    EXPECT_TRUE(EffectProcessor::apply_effect(effect, set));
    EXPECT_NEAR(set.get("Health")->current_value, 42.0f, 1e-6f);
}

TEST(EffectProcessor, NonExistentAttributeReturnsFalse) {
    AttributeSet set("Stats");
    set.add({"Health", 100.0f, 100.0f, 0.0f, 200.0f});

    Effect effect;
    effect.modifiers.push_back({"Mana", ModifierOp::Add, 10.0f});

    EXPECT_FALSE(EffectProcessor::apply_effect(effect, set));
}

TEST(EffectProcessor, ResetToBase) {
    AttributeSet set("Stats");
    set.add({"Health", 100.0f, 100.0f, 0.0f, 200.0f});
    set.add({"Mana", 50.0f, 50.0f, 0.0f, 100.0f});

    set.set_value("Health", 30.0f);
    set.set_value("Mana", 10.0f);

    EffectProcessor::reset_to_base(set);

    EXPECT_NEAR(set.get("Health")->current_value, 100.0f, 1e-6f);
    EXPECT_NEAR(set.get("Mana")->current_value, 50.0f, 1e-6f);
}

// ---------------------------------------------------------------------------
// GameplaySystem tests
// ---------------------------------------------------------------------------

TEST(GameplaySystem, TickRemovesExpiredEffects) {
    AttributeSetComponent attrs{AttributeSet("Stats")};
    attrs.attributes.add({"Health", 100.0f, 100.0f, 0.0f, 200.0f});

    ActiveEffectsComponent effects;
    Effect burn;
    burn.name = "Burn";
    burn.duration_policy = DurationPolicy::Duration;
    burn.duration = 1.0f;
    burn.elapsed = 0.0f;
    burn.modifiers.push_back({"Health", ModifierOp::Add, -10.0f});
    effects.effects.push_back(burn);

    AbilitySetComponent abilities;

    // Tick past the duration.
    GameplaySystem::tick(attrs, effects, abilities, 1.5f);

    EXPECT_TRUE(effects.effects.empty());
    // After removal and reset, health should be back to base.
    EXPECT_NEAR(attrs.attributes.get("Health")->current_value, 100.0f, 1e-6f);
}

TEST(GameplaySystem, TickReappliesActiveEffects) {
    AttributeSetComponent attrs{AttributeSet("Stats")};
    attrs.attributes.add({"Health", 100.0f, 100.0f, 0.0f, 200.0f});

    ActiveEffectsComponent effects;
    Effect regen;
    regen.name = "Regen";
    regen.duration_policy = DurationPolicy::Infinite;
    regen.modifiers.push_back({"Health", ModifierOp::Add, 20.0f});
    effects.effects.push_back(regen);

    AbilitySetComponent abilities;

    GameplaySystem::tick(attrs, effects, abilities, 0.1f);

    // Base 100 + 20 from regen = 120.
    EXPECT_NEAR(attrs.attributes.get("Health")->current_value, 120.0f, 1e-6f);
}

TEST(GameplaySystem, ActivateAbilityAppliesEffects) {
    AttributeSetComponent attrs{AttributeSet("Stats")};
    attrs.attributes.add({"Health", 100.0f, 100.0f, 0.0f, 200.0f});

    ActiveEffectsComponent effects;
    AbilitySetComponent abilities;

    Ability fireball;
    fireball.name = "Fireball";
    fireball.cooldown_duration = 2.0f;
    Effect burn;
    burn.name = "BurnDamage";
    burn.duration_policy = DurationPolicy::Duration;
    burn.duration = 3.0f;
    burn.modifiers.push_back({"Health", ModifierOp::Add, -15.0f});
    burn.tags.push_back("dot");
    fireball.effects.push_back(burn);
    abilities.abilities.push_back(fireball);

    EXPECT_TRUE(GameplaySystem::activate_ability("Fireball", abilities, effects, attrs));
    EXPECT_EQ(effects.effects.size(), 1u);
    EXPECT_TRUE(GameplaySystem::has_effect_tag(effects, "dot"));
}

TEST(GameplaySystem, ActivateAbilityBlockedByTag) {
    AttributeSetComponent attrs{AttributeSet("Stats")};
    attrs.attributes.add({"Health", 100.0f, 100.0f, 0.0f, 200.0f});

    ActiveEffectsComponent effects;
    // Add an effect with a "silenced" tag.
    Effect silence;
    silence.name = "Silence";
    silence.duration_policy = DurationPolicy::Infinite;
    silence.tags.push_back("silenced");
    effects.effects.push_back(silence);

    AbilitySetComponent abilities;
    Ability fireball;
    fireball.name = "Fireball";
    fireball.blocked_by_tags.push_back("silenced");
    abilities.abilities.push_back(fireball);

    EXPECT_FALSE(GameplaySystem::activate_ability("Fireball", abilities, effects, attrs));
}

TEST(GameplaySystem, HasEffectTag) {
    ActiveEffectsComponent effects;
    Effect buff;
    buff.name = "Shield";
    buff.duration_policy = DurationPolicy::Infinite;
    buff.tags.push_back("defense");
    buff.tags.push_back("magic");
    effects.effects.push_back(buff);

    EXPECT_TRUE(GameplaySystem::has_effect_tag(effects, "defense"));
    EXPECT_TRUE(GameplaySystem::has_effect_tag(effects, "magic"));
    EXPECT_FALSE(GameplaySystem::has_effect_tag(effects, "offense"));
}

TEST(GameplaySystem, FullGameplayLoop) {
    // Setup entity with health.
    AttributeSetComponent attrs{AttributeSet("PlayerStats")};
    attrs.attributes.add({"Health", 100.0f, 100.0f, 0.0f, 200.0f});

    ActiveEffectsComponent effects;
    AbilitySetComponent abilities;

    // Apply a damage-over-time effect (Duration, 2 seconds).
    Effect poison;
    poison.name = "Poison";
    poison.duration_policy = DurationPolicy::Duration;
    poison.duration = 2.0f;
    poison.modifiers.push_back({"Health", ModifierOp::Add, -10.0f});
    poison.tags.push_back("dot");
    poison.tags.push_back("poison");

    GameplaySystem::apply_effect(effects, attrs, poison);
    EXPECT_EQ(effects.effects.size(), 1u);

    // Tick 1: effect is still active.
    GameplaySystem::tick(attrs, effects, abilities, 1.0f);
    EXPECT_EQ(effects.effects.size(), 1u);
    EXPECT_NEAR(attrs.attributes.get("Health")->current_value, 90.0f, 1e-6f);

    // Tick 2: effect expires and is removed.
    GameplaySystem::tick(attrs, effects, abilities, 1.5f);
    EXPECT_TRUE(effects.effects.empty());
    EXPECT_NEAR(attrs.attributes.get("Health")->current_value, 100.0f, 1e-6f);
}
