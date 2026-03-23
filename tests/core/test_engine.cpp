#include <gtest/gtest.h>
#include "kepler/core/engine.hpp"

TEST(Engine, InitializeAndShutdown) {
    kepler::Engine engine;
    EXPECT_FALSE(engine.is_initialized());

    kepler::EngineConfig cfg;
    cfg.project_name = "TestProject";
    cfg.headless = true;

    EXPECT_TRUE(engine.initialize(cfg));
    EXPECT_TRUE(engine.is_initialized());
    EXPECT_EQ(engine.config().project_name, "TestProject");

    engine.shutdown();
    EXPECT_FALSE(engine.is_initialized());
}

TEST(Engine, DoubleInitializeReturnsFalse) {
    kepler::Engine engine;
    kepler::EngineConfig cfg;

    EXPECT_TRUE(engine.initialize(cfg));
    EXPECT_FALSE(engine.initialize(cfg));

    engine.shutdown();
}
