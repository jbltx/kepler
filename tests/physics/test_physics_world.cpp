#include <gtest/gtest.h>
#include "kepler/physics/physics_world.hpp"

using namespace kepler::physics;
using namespace kepler;

TEST(PhysicsWorld, NotInitializedByDefault) {
    PhysicsWorld world;
    EXPECT_FALSE(world.is_initialized());
}

TEST(PhysicsWorld, Initialize) {
    PhysicsWorld world;
    EXPECT_TRUE(world.initialize());
    EXPECT_TRUE(world.is_initialized());
    world.shutdown();
}

TEST(PhysicsWorld, InitializeWithConfig) {
    PhysicsWorld world;
    PhysicsConfig config;
    config.gravity_y = -10.0f;
    config.max_bodies = 2048;
    EXPECT_TRUE(world.initialize(config));
    EXPECT_FLOAT_EQ(world.config().gravity_y, -10.0f);
    EXPECT_EQ(world.config().max_bodies, 2048u);
    world.shutdown();
}

TEST(PhysicsWorld, DoubleInitializeReturnsFalse) {
    PhysicsWorld world;
    EXPECT_TRUE(world.initialize());
    EXPECT_FALSE(world.initialize());
    world.shutdown();
}

TEST(PhysicsWorld, Shutdown) {
    PhysicsWorld world;
    world.initialize();
    world.shutdown();
    EXPECT_FALSE(world.is_initialized());
}

TEST(PhysicsWorld, StepAccumulatesTime) {
    PhysicsWorld world;
    PhysicsConfig config;
    config.fixed_timestep = 1.0f / 60.0f;
    world.initialize(config);

    world.step(1.0f / 60.0f);
    EXPECT_GT(world.simulation_time(), 0.0f);

    world.shutdown();
}

TEST(PhysicsWorld, StepDoesNothingWhenNotInitialized) {
    PhysicsWorld world;
    world.step(1.0f / 60.0f);
    EXPECT_FLOAT_EQ(world.simulation_time(), 0.0f);
}
