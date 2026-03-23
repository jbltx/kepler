#include <gtest/gtest.h>
#include "kepler/core/uuid.hpp"

TEST(UUID, GenerateProducesNonNil) {
    auto id = kepler::UUID::generate();
    EXPECT_FALSE(id.is_nil());
}

TEST(UUID, GenerateProducesUniqueValues) {
    auto a = kepler::UUID::generate();
    auto b = kepler::UUID::generate();
    EXPECT_NE(a, b);
}

TEST(UUID, RoundTripStringConversion) {
    auto original = kepler::UUID::generate();
    auto str = original.to_string();
    EXPECT_EQ(str.size(), 36u);

    auto parsed = kepler::UUID::from_string(str);
    EXPECT_EQ(original, parsed);
}

TEST(UUID, NilIsDefault) {
    kepler::UUID nil{};
    EXPECT_TRUE(nil.is_nil());
}

TEST(UUID, ParseKnownString) {
    auto id = kepler::UUID::from_string("550e8400-e29b-41d4-a716-446655440000");
    EXPECT_FALSE(id.is_nil());
    EXPECT_EQ(id.to_string(), "550e8400-e29b-41d4-a716-446655440000");
}

TEST(UUID, InvalidStringThrows) {
    EXPECT_THROW(kepler::UUID::from_string("not-a-uuid"), std::invalid_argument);
}
