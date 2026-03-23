#include <gtest/gtest.h>
#include "kepler/ugas/ugas_serializer.hpp"

using namespace kepler::ugas;

// ---------------------------------------------------------------------------
// Attribute round-trip
// ---------------------------------------------------------------------------

TEST(UGASSerializer, AttributeRoundTrip) {
    Attribute attr;
    attr.name = "Health";
    attr.base_value = 100.0f;
    attr.current_value = 100.0f;
    attr.min_value = 0.0f;
    attr.max_value = 200.0f;

    std::string yaml = UGASSerializer::attribute_to_yaml(attr);
    Attribute loaded = UGASSerializer::attribute_from_yaml(yaml);

    EXPECT_EQ(loaded.name, "Health");
    EXPECT_NEAR(loaded.base_value, 100.0f, 1e-6f);
    EXPECT_NEAR(loaded.current_value, 100.0f, 1e-6f);
    EXPECT_NEAR(loaded.min_value, 0.0f, 1e-6f);
    EXPECT_NEAR(loaded.max_value, 200.0f, 1e-6f);
}

// ---------------------------------------------------------------------------
// AttributeSet round-trip
// ---------------------------------------------------------------------------

TEST(UGASSerializer, AttributeSetRoundTrip) {
    AttributeSet set("PlayerStats");
    set.add({"Health", 100.0f, 100.0f, 0.0f, 200.0f});
    set.add({"Mana", 50.0f, 50.0f, 0.0f, 100.0f});

    std::string yaml = UGASSerializer::attribute_set_to_yaml(set);
    AttributeSet loaded = UGASSerializer::attribute_set_from_yaml(yaml);

    EXPECT_EQ(loaded.name(), "PlayerStats");
    EXPECT_EQ(loaded.size(), 2u);

    auto health = loaded.get("Health");
    ASSERT_TRUE(health.has_value());
    EXPECT_NEAR(health->base_value, 100.0f, 1e-6f);
    EXPECT_NEAR(health->max_value, 200.0f, 1e-6f);

    auto mana = loaded.get("Mana");
    ASSERT_TRUE(mana.has_value());
    EXPECT_NEAR(mana->base_value, 50.0f, 1e-6f);
}

// ---------------------------------------------------------------------------
// Effect round-trip
// ---------------------------------------------------------------------------

TEST(UGASSerializer, EffectRoundTrip) {
    Effect effect;
    effect.name = "Poison";
    effect.duration_policy = DurationPolicy::Duration;
    effect.duration = 5.0f;
    effect.modifiers.push_back({"Health", ModifierOp::Add, -10.0f});
    effect.modifiers.push_back({"Speed", ModifierOp::Multiply, 0.5f});
    effect.tags.push_back("dot");
    effect.tags.push_back("poison");

    std::string yaml = UGASSerializer::effect_to_yaml(effect);
    Effect loaded = UGASSerializer::effect_from_yaml(yaml);

    EXPECT_EQ(loaded.name, "Poison");
    EXPECT_EQ(loaded.duration_policy, DurationPolicy::Duration);
    EXPECT_NEAR(loaded.duration, 5.0f, 1e-6f);

    ASSERT_EQ(loaded.modifiers.size(), 2u);
    EXPECT_EQ(loaded.modifiers[0].attribute_name, "Health");
    EXPECT_EQ(loaded.modifiers[0].op, ModifierOp::Add);
    EXPECT_NEAR(loaded.modifiers[0].value, -10.0f, 1e-6f);
    EXPECT_EQ(loaded.modifiers[1].attribute_name, "Speed");
    EXPECT_EQ(loaded.modifiers[1].op, ModifierOp::Multiply);

    ASSERT_EQ(loaded.tags.size(), 2u);
    EXPECT_EQ(loaded.tags[0], "dot");
    EXPECT_EQ(loaded.tags[1], "poison");
}

// ---------------------------------------------------------------------------
// Ability round-trip
// ---------------------------------------------------------------------------

TEST(UGASSerializer, AbilityRoundTrip) {
    Ability ability;
    ability.name = "Fireball";
    ability.trigger = AbilityTrigger::OnInput;
    ability.cooldown_duration = 2.0f;
    ability.required_tags.push_back("mage");
    ability.blocked_by_tags.push_back("silenced");

    Effect burn;
    burn.name = "BurnDamage";
    burn.duration_policy = DurationPolicy::Duration;
    burn.duration = 3.0f;
    burn.modifiers.push_back({"Health", ModifierOp::Add, -20.0f});
    burn.tags.push_back("fire");
    ability.effects.push_back(burn);

    std::string yaml = UGASSerializer::ability_to_yaml(ability);
    Ability loaded = UGASSerializer::ability_from_yaml(yaml);

    EXPECT_EQ(loaded.name, "Fireball");
    EXPECT_EQ(loaded.trigger, AbilityTrigger::OnInput);
    EXPECT_NEAR(loaded.cooldown_duration, 2.0f, 1e-6f);

    ASSERT_EQ(loaded.required_tags.size(), 1u);
    EXPECT_EQ(loaded.required_tags[0], "mage");

    ASSERT_EQ(loaded.blocked_by_tags.size(), 1u);
    EXPECT_EQ(loaded.blocked_by_tags[0], "silenced");

    ASSERT_EQ(loaded.effects.size(), 1u);
    EXPECT_EQ(loaded.effects[0].name, "BurnDamage");
    EXPECT_EQ(loaded.effects[0].duration_policy, DurationPolicy::Duration);
    EXPECT_NEAR(loaded.effects[0].duration, 3.0f, 1e-6f);
    ASSERT_EQ(loaded.effects[0].modifiers.size(), 1u);
    EXPECT_EQ(loaded.effects[0].modifiers[0].attribute_name, "Health");
    ASSERT_EQ(loaded.effects[0].tags.size(), 1u);
    EXPECT_EQ(loaded.effects[0].tags[0], "fire");
}
