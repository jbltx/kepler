#pragma once

#include "kepler/core/types.hpp"
#include "kepler/core/uuid.hpp"
#include "kepler/core/log.hpp"

#include <optional>
#include <string>
#include <unordered_map>

namespace kepler::audio {

/// Playback state of a sound.
enum class PlaybackState : u8 {
    Stopped,
    Playing,
    Paused
};

/// Configuration for a sound instance.
struct SoundDesc {
    std::string file_path;
    f32 volume = 1.0f;
    f32 pitch = 1.0f;
    bool looping = false;
    bool spatial = false;
    f32 position_x = 0.0f;
    f32 position_y = 0.0f;
    f32 position_z = 0.0f;
};

/// Information about a playing sound.
struct SoundInstance {
    UUID id;
    SoundDesc desc;
    PlaybackState state = PlaybackState::Stopped;
    f32 elapsed_time = 0.0f;
};

/// Manages sound instances (miniaudio-style stub).
class SoundManager {
public:
    /// Play a sound and return its UUID handle.
    UUID play(const SoundDesc& desc);

    /// Stop a playing sound.
    bool stop(const UUID& sound_id);

    /// Pause a playing sound.
    bool pause(const UUID& sound_id);

    /// Resume a paused sound.
    bool resume(const UUID& sound_id);

    /// Set the volume for a specific sound.
    void set_volume(const UUID& sound_id, f32 volume);

    /// Get information about a sound instance.
    [[nodiscard]] std::optional<SoundInstance> get_instance(const UUID& sound_id) const;

    /// Get the number of active (playing or paused) sounds.
    [[nodiscard]] std::size_t active_count() const;

    /// Get total number of managed sound instances.
    [[nodiscard]] std::size_t total_count() const { return instances_.size(); }

    /// Remove all stopped sounds from the manager.
    void cleanup_stopped();

private:
    std::unordered_map<UUID, SoundInstance> instances_;
};

} // namespace kepler::audio
