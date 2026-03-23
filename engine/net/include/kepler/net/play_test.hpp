#pragma once

#include "kepler/core/types.hpp"
#include "kepler/core/uuid.hpp"
#include "kepler/core/log.hpp"

#include <optional>
#include <string>
#include <unordered_map>
#include <vector>

namespace kepler::net {

/// State of a play-test session.
enum class PlayTestState : u8 {
    Idle,
    Starting,
    Running,
    Paused,
    Stopped
};

/// A connected player in a play-test session.
struct PlayTestPlayer {
    UUID player_id;
    std::string display_name;
    bool is_host = false;
    u32 latency_ms = 0;
};

/// Configuration for a play-test session.
struct PlayTestConfig {
    u16 port = 7777;
    u32 max_players = 8;
    f32 tick_rate = 60.0f;
    std::string map_name = "default";
};

/// Manages networked play-testing sessions from within the editor.
/// Players can join a live session to test multiplayer gameplay.
class PlayTestServer {
public:
    /// Start a play-test session with the given config.
    bool start(const PlayTestConfig& config = {});

    /// Stop the current play-test session.
    void stop();

    /// Pause the play-test session.
    bool pause();

    /// Resume a paused play-test session.
    bool resume();

    /// Add a player to the session.
    UUID add_player(const std::string& display_name, bool is_host = false);

    /// Remove a player from the session.
    bool remove_player(const UUID& player_id);

    /// Get information about a player.
    [[nodiscard]] std::optional<PlayTestPlayer> get_player(const UUID& player_id) const;

    /// Get all connected players.
    [[nodiscard]] std::vector<PlayTestPlayer> all_players() const;

    /// Get the number of connected players.
    [[nodiscard]] std::size_t player_count() const { return players_.size(); }

    /// Get the current session state.
    [[nodiscard]] PlayTestState state() const { return state_; }

    /// Get the session config.
    [[nodiscard]] const PlayTestConfig& config() const { return config_; }

    /// Tick the server simulation (stub).
    void tick(f32 delta_time);

    /// Get the total number of ticks processed.
    [[nodiscard]] u64 tick_count() const { return tick_count_; }

private:
    PlayTestConfig config_;
    PlayTestState state_ = PlayTestState::Idle;
    std::unordered_map<UUID, PlayTestPlayer> players_;
    u64 tick_count_ = 0;
};

} // namespace kepler::net
