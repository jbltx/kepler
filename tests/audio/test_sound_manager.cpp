#include <gtest/gtest.h>
#include "kepler/audio/sound_manager.hpp"

using namespace kepler::audio;
using namespace kepler;

TEST(SoundManager, PlayReturnsValidId) {
    SoundManager mgr;
    SoundDesc desc;
    desc.file_path = "test.wav";
    UUID id = mgr.play(desc);
    EXPECT_FALSE(id.is_nil());
    EXPECT_EQ(mgr.total_count(), 1u);
}

TEST(SoundManager, PlaySetsStatePlaying) {
    SoundManager mgr;
    SoundDesc desc;
    desc.file_path = "bgm.ogg";
    UUID id = mgr.play(desc);
    auto inst = mgr.get_instance(id);
    ASSERT_TRUE(inst.has_value());
    EXPECT_EQ(inst->state, PlaybackState::Playing);
}

TEST(SoundManager, StopSound) {
    SoundManager mgr;
    SoundDesc desc;
    desc.file_path = "sfx.wav";
    UUID id = mgr.play(desc);
    EXPECT_TRUE(mgr.stop(id));
    auto inst = mgr.get_instance(id);
    ASSERT_TRUE(inst.has_value());
    EXPECT_EQ(inst->state, PlaybackState::Stopped);
}

TEST(SoundManager, PauseAndResume) {
    SoundManager mgr;
    SoundDesc desc;
    desc.file_path = "music.mp3";
    UUID id = mgr.play(desc);

    EXPECT_TRUE(mgr.pause(id));
    auto inst = mgr.get_instance(id);
    ASSERT_TRUE(inst.has_value());
    EXPECT_EQ(inst->state, PlaybackState::Paused);

    EXPECT_TRUE(mgr.resume(id));
    inst = mgr.get_instance(id);
    ASSERT_TRUE(inst.has_value());
    EXPECT_EQ(inst->state, PlaybackState::Playing);
}

TEST(SoundManager, PauseNotPlayingReturnsFalse) {
    SoundManager mgr;
    SoundDesc desc;
    desc.file_path = "test.wav";
    UUID id = mgr.play(desc);
    mgr.stop(id);
    EXPECT_FALSE(mgr.pause(id));
}

TEST(SoundManager, ResumeNotPausedReturnsFalse) {
    SoundManager mgr;
    SoundDesc desc;
    desc.file_path = "test.wav";
    UUID id = mgr.play(desc);
    EXPECT_FALSE(mgr.resume(id));  // Already playing, not paused
}

TEST(SoundManager, SetVolume) {
    SoundManager mgr;
    SoundDesc desc;
    desc.file_path = "test.wav";
    desc.volume = 1.0f;
    UUID id = mgr.play(desc);

    mgr.set_volume(id, 0.5f);
    auto inst = mgr.get_instance(id);
    ASSERT_TRUE(inst.has_value());
    EXPECT_FLOAT_EQ(inst->desc.volume, 0.5f);
}

TEST(SoundManager, GetNonExistentReturnsNullopt) {
    SoundManager mgr;
    UUID fake = UUID::generate();
    EXPECT_FALSE(mgr.get_instance(fake).has_value());
}

TEST(SoundManager, ActiveCount) {
    SoundManager mgr;
    SoundDesc desc;
    desc.file_path = "a.wav";
    UUID id1 = mgr.play(desc);
    desc.file_path = "b.wav";
    UUID id2 = mgr.play(desc);
    desc.file_path = "c.wav";
    mgr.play(desc);

    mgr.stop(id1);
    EXPECT_EQ(mgr.active_count(), 2u);
}

TEST(SoundManager, CleanupStopped) {
    SoundManager mgr;
    SoundDesc desc;
    desc.file_path = "a.wav";
    UUID id1 = mgr.play(desc);
    desc.file_path = "b.wav";
    mgr.play(desc);

    mgr.stop(id1);
    EXPECT_EQ(mgr.total_count(), 2u);

    mgr.cleanup_stopped();
    EXPECT_EQ(mgr.total_count(), 1u);
}
