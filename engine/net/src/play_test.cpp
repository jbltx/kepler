#include "kepler/net/play_test.hpp"

namespace kepler::net {

bool PlayTestServer::start(const PlayTestConfig& config) {
    if (state_ != PlayTestState::Idle && state_ != PlayTestState::Stopped) return false;
    config_ = config;
    state_ = PlayTestState::Running;
    tick_count_ = 0;
    Log::write(LogLevel::Info, "PlayTest",
        "Play-test session started on port " + std::to_string(config.port) +
        " map: " + config.map_name +
        " max_players: " + std::to_string(config.max_players));
    return true;
}

void PlayTestServer::stop() {
    if (state_ == PlayTestState::Idle || state_ == PlayTestState::Stopped) return;
    players_.clear();
    state_ = PlayTestState::Stopped;
    Log::write(LogLevel::Info, "PlayTest", "Play-test session stopped");
}

bool PlayTestServer::pause() {
    if (state_ != PlayTestState::Running) return false;
    state_ = PlayTestState::Paused;
    Log::write(LogLevel::Info, "PlayTest", "Play-test session paused");
    return true;
}

bool PlayTestServer::resume() {
    if (state_ != PlayTestState::Paused) return false;
    state_ = PlayTestState::Running;
    Log::write(LogLevel::Info, "PlayTest", "Play-test session resumed");
    return true;
}

UUID PlayTestServer::add_player(const std::string& display_name, bool is_host) {
    if (state_ != PlayTestState::Running && state_ != PlayTestState::Paused) return {};
    if (players_.size() >= config_.max_players) return {};

    UUID id = UUID::generate();
    PlayTestPlayer player;
    player.player_id = id;
    player.display_name = display_name;
    player.is_host = is_host;
    player.latency_ms = 0;
    players_[id] = player;

    Log::write(LogLevel::Info, "PlayTest",
        "Player joined: " + display_name + " [" + id.to_string() + "]" +
        (is_host ? " (host)" : ""));
    return id;
}

bool PlayTestServer::remove_player(const UUID& player_id) {
    auto it = players_.find(player_id);
    if (it == players_.end()) return false;
    Log::write(LogLevel::Info, "PlayTest", "Player left: " + it->second.display_name);
    players_.erase(it);
    return true;
}

std::optional<PlayTestPlayer> PlayTestServer::get_player(const UUID& player_id) const {
    auto it = players_.find(player_id);
    if (it == players_.end()) return std::nullopt;
    return it->second;
}

std::vector<PlayTestPlayer> PlayTestServer::all_players() const {
    std::vector<PlayTestPlayer> result;
    result.reserve(players_.size());
    for (const auto& [id, player] : players_) {
        result.push_back(player);
    }
    return result;
}

void PlayTestServer::tick(f32 /*delta_time*/) {
    if (state_ != PlayTestState::Running) return;
    ++tick_count_;
}

} // namespace kepler::net
