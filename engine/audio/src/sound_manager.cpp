#include "kepler/audio/sound_manager.hpp"

namespace kepler::audio {

UUID SoundManager::play(const SoundDesc& desc) {
    UUID id = UUID::generate();
    SoundInstance instance;
    instance.id = id;
    instance.desc = desc;
    instance.state = PlaybackState::Playing;
    instance.elapsed_time = 0.0f;
    instances_[id] = instance;
    Log::write(LogLevel::Debug, "Audio", "Playing sound: " + desc.file_path + " [" + id.to_string() + "]");
    return id;
}

bool SoundManager::stop(const UUID& sound_id) {
    auto it = instances_.find(sound_id);
    if (it == instances_.end()) return false;
    it->second.state = PlaybackState::Stopped;
    Log::write(LogLevel::Debug, "Audio", "Stopped sound: " + sound_id.to_string());
    return true;
}

bool SoundManager::pause(const UUID& sound_id) {
    auto it = instances_.find(sound_id);
    if (it == instances_.end()) return false;
    if (it->second.state != PlaybackState::Playing) return false;
    it->second.state = PlaybackState::Paused;
    Log::write(LogLevel::Debug, "Audio", "Paused sound: " + sound_id.to_string());
    return true;
}

bool SoundManager::resume(const UUID& sound_id) {
    auto it = instances_.find(sound_id);
    if (it == instances_.end()) return false;
    if (it->second.state != PlaybackState::Paused) return false;
    it->second.state = PlaybackState::Playing;
    Log::write(LogLevel::Debug, "Audio", "Resumed sound: " + sound_id.to_string());
    return true;
}

void SoundManager::set_volume(const UUID& sound_id, f32 volume) {
    auto it = instances_.find(sound_id);
    if (it != instances_.end()) {
        if (volume < 0.0f) volume = 0.0f;
        if (volume > 1.0f) volume = 1.0f;
        it->second.desc.volume = volume;
    }
}

std::optional<SoundInstance> SoundManager::get_instance(const UUID& sound_id) const {
    auto it = instances_.find(sound_id);
    if (it == instances_.end()) return std::nullopt;
    return it->second;
}

std::size_t SoundManager::active_count() const {
    std::size_t count = 0;
    for (const auto& [id, inst] : instances_) {
        if (inst.state == PlaybackState::Playing || inst.state == PlaybackState::Paused) {
            ++count;
        }
    }
    return count;
}

void SoundManager::cleanup_stopped() {
    for (auto it = instances_.begin(); it != instances_.end(); ) {
        if (it->second.state == PlaybackState::Stopped) {
            it = instances_.erase(it);
        } else {
            ++it;
        }
    }
}

} // namespace kepler::audio
