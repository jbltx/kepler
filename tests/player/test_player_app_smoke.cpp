#include <gtest/gtest.h>
#include "kepler/player/player_app.hpp"

using kepler::player::PlayerApp;
using kepler::player::PlayerAppConfig;

TEST(PlayerAppSmoke, HeadlessInitShutdown) {
    PlayerApp app;
    PlayerAppConfig cfg;
    cfg.headless = true;
    cfg.project_name = "smoke";

    ASSERT_TRUE(app.initialize(cfg));
    EXPECT_TRUE(app.is_initialized());
    EXPECT_EQ(app.window(), nullptr);

    app.shutdown();
    EXPECT_FALSE(app.is_initialized());
}

TEST(PlayerAppSmoke, HeadlessTicksRun) {
    PlayerApp app;
    PlayerAppConfig cfg;
    cfg.headless = true;

    ASSERT_TRUE(app.initialize(cfg));
    for (int i = 0; i < 8; ++i) {
        EXPECT_TRUE(app.tick());
    }
    app.request_quit();
    EXPECT_FALSE(app.tick());
}

TEST(PlayerAppSmoke, PlaceholderSceneHasOneEntity) {
    PlayerApp app;
    PlayerAppConfig cfg;
    cfg.headless = true;

    ASSERT_TRUE(app.initialize(cfg));
    ASSERT_NE(app.world(), nullptr);
    EXPECT_EQ(app.world()->entity_count(), 1);
}
