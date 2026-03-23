#include "kepler/audio/audio_engine.hpp"

namespace kepler::audio {

bool AudioEngine::initialize(const AudioConfig& config) {
    if (initialized_) return false;
    config_ = config;
    Log::write(LogLevel::Info, "Audio", "Audio engine initialized (miniaudio stub)");
    Log::write(LogLevel::Info, "Audio",
        "Sample rate: " + std::to_string(config.sample_rate) +
        " channels: " + std::to_string(config.channels) +
        " buffer: " + std::to_string(config.buffer_size_frames) + " frames");
    initialized_ = true;
    return true;
}

void AudioEngine::shutdown() {
    if (!initialized_) return;
    Log::write(LogLevel::Info, "Audio", "Audio engine shut down");
    initialized_ = false;
    active_count_ = 0;
}

void AudioEngine::set_master_volume(f32 volume) {
    if (volume < 0.0f) volume = 0.0f;
    if (volume > 1.0f) volume = 1.0f;
    config_.master_volume = volume;
    Log::write(LogLevel::Debug, "Audio", "Master volume set to " + std::to_string(volume));
}

} // namespace kepler::audio
