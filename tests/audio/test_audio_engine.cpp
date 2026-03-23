#include <gtest/gtest.h>
#include "kepler/audio/audio_engine.hpp"

using namespace kepler::audio;
using namespace kepler;

TEST(AudioEngine, NotInitializedByDefault) {
    AudioEngine engine;
    EXPECT_FALSE(engine.is_initialized());
}

TEST(AudioEngine, Initialize) {
    AudioEngine engine;
    EXPECT_TRUE(engine.initialize());
    EXPECT_TRUE(engine.is_initialized());
    engine.shutdown();
}

TEST(AudioEngine, InitializeWithConfig) {
    AudioEngine engine;
    AudioConfig config;
    config.sample_rate = 48000;
    config.channels = 1;
    config.buffer_size_frames = 1024;
    EXPECT_TRUE(engine.initialize(config));
    EXPECT_EQ(engine.config().sample_rate, 48000u);
    EXPECT_EQ(engine.config().channels, 1u);
    engine.shutdown();
}

TEST(AudioEngine, DoubleInitializeReturnsFalse) {
    AudioEngine engine;
    EXPECT_TRUE(engine.initialize());
    EXPECT_FALSE(engine.initialize());
    engine.shutdown();
}

TEST(AudioEngine, Shutdown) {
    AudioEngine engine;
    engine.initialize();
    engine.shutdown();
    EXPECT_FALSE(engine.is_initialized());
}

TEST(AudioEngine, SetMasterVolume) {
    AudioEngine engine;
    engine.initialize();
    engine.set_master_volume(0.5f);
    EXPECT_FLOAT_EQ(engine.master_volume(), 0.5f);
    engine.shutdown();
}

TEST(AudioEngine, MasterVolumeClamped) {
    AudioEngine engine;
    engine.initialize();

    engine.set_master_volume(-0.5f);
    EXPECT_FLOAT_EQ(engine.master_volume(), 0.0f);

    engine.set_master_volume(2.0f);
    EXPECT_FLOAT_EQ(engine.master_volume(), 1.0f);

    engine.shutdown();
}
