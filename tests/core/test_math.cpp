#include <gtest/gtest.h>
#include "kepler/core/math.hpp"

#include <cmath>

TEST(Math, TransformDefaultIsIdentity) {
    kepler::Transform t;
    auto m = t.to_matrix();

    // Should be close to identity
    for (int i = 0; i < 4; ++i) {
        for (int j = 0; j < 4; ++j) {
            float expected = (i == j) ? 1.0f : 0.0f;
            EXPECT_NEAR(m[i][j], expected, 1e-6f);
        }
    }
}

TEST(Math, TransformTranslation) {
    kepler::Transform t;
    t.position = {1.0f, 2.0f, 3.0f};
    auto m = t.to_matrix();

    EXPECT_NEAR(m[3][0], 1.0f, 1e-6f);
    EXPECT_NEAR(m[3][1], 2.0f, 1e-6f);
    EXPECT_NEAR(m[3][2], 3.0f, 1e-6f);
}

TEST(Math, TransformScale) {
    kepler::Transform t;
    t.scale = {2.0f, 3.0f, 4.0f};
    auto m = t.to_matrix();

    EXPECT_NEAR(m[0][0], 2.0f, 1e-6f);
    EXPECT_NEAR(m[1][1], 3.0f, 1e-6f);
    EXPECT_NEAR(m[2][2], 4.0f, 1e-6f);
}
