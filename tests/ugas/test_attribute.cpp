#include <gtest/gtest.h>
#include "kepler/ugas/attribute.hpp"

TEST(AttributeSet, AddAndGet) {
    kepler::ugas::AttributeSet set("PlayerStats");
    EXPECT_EQ(set.name(), "PlayerStats");

    kepler::ugas::Attribute health;
    health.name = "Health";
    health.base_value = 100.0f;
    health.current_value = 100.0f;
    health.max_value = 100.0f;

    EXPECT_TRUE(set.add(health));
    EXPECT_FALSE(set.add(health)); // duplicate
    EXPECT_EQ(set.size(), 1u);

    auto found = set.get("Health");
    ASSERT_TRUE(found.has_value());
    EXPECT_EQ(found->current_value, 100.0f);
}

TEST(AttributeSet, SetValueClamps) {
    kepler::ugas::AttributeSet set("Stats");
    kepler::ugas::Attribute hp{"Health", 100, 100, 0, 200};
    set.add(hp);

    EXPECT_TRUE(set.set_value("Health", 250.0f));
    EXPECT_EQ(set.get("Health")->current_value, 200.0f);

    EXPECT_TRUE(set.set_value("Health", -50.0f));
    EXPECT_EQ(set.get("Health")->current_value, 0.0f);
}

TEST(AttributeSet, ModifyDelta) {
    kepler::ugas::AttributeSet set("Stats");
    kepler::ugas::Attribute mana{"Mana", 50, 50, 0, 100};
    set.add(mana);

    set.modify("Mana", -30.0f);
    EXPECT_NEAR(set.get("Mana")->current_value, 20.0f, 1e-6f);

    set.modify("Mana", 90.0f);
    EXPECT_NEAR(set.get("Mana")->current_value, 100.0f, 1e-6f);
}

TEST(AttributeSet, NonExistentReturnsFalse) {
    kepler::ugas::AttributeSet set("Empty");
    EXPECT_FALSE(set.set_value("Missing", 42.0f));
    EXPECT_FALSE(set.modify("Missing", 1.0f));
    EXPECT_FALSE(set.get("Missing").has_value());
}
