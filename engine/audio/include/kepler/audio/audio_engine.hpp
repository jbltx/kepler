#pragma once

#include "kepler/core/types.hpp"
#include "kepler/core/log.hpp"

namespace kepler::audio {

/// Configuration for the audio engine.
struct AudioConfig {
    u32 sample_rate = 44100;
    u32 channels = 2;
    u32 buffer_size_frames = 512;
    f32 master_volume = 1.0f;
};

/// Audio engine stub — provides the interface for a miniaudio-based
/// audio engine. All methods are stubs until miniaudio is integrated.
class AudioEngine {
public:
    /// Initialize the audio engine.
    bool initialize(const AudioConfig& config = {});

    /// Shut down the audio engine.
    void shutdown();

    /// Set the master volume (0.0 to 1.0).
    void set_master_volume(f32 volume);

    /// Get the current master volume.
    [[nodiscard]] f32 master_volume() const { return config_.master_volume; }

    /// Get the number of active sounds currently playing.
    [[nodiscard]] u32 active_sound_count() const { return active_count_; }

    [[nodiscard]] bool is_initialized() const { return initialized_; }
    [[nodiscard]] const AudioConfig& config() const { return config_; }

private:
    AudioConfig config_;
    bool initialized_ = false;
    u32 active_count_ = 0;
};

} // namespace kepler::audio
