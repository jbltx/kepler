#include <gtest/gtest.h>
#include "kepler/net/play_test.hpp"

using namespace kepler::net;
using namespace kepler;

TEST(PlayTestServer, InitialState) {
    PlayTestServer server;
    EXPECT_EQ(server.state(), PlayTestState::Idle);
    EXPECT_EQ(server.player_count(), 0u);
}

TEST(PlayTestServer, Start) {
    PlayTestServer server;
    EXPECT_TRUE(server.start());
    EXPECT_EQ(server.state(), PlayTestState::Running);
}

TEST(PlayTestServer, StartWithConfig) {
    PlayTestServer server;
    PlayTestConfig config;
    config.port = 8888;
    config.max_players = 4;
    config.map_name = "test_map";
    EXPECT_TRUE(server.start(config));
    EXPECT_EQ(server.config().port, 8888u);
    EXPECT_EQ(server.config().max_players, 4u);
    EXPECT_EQ(server.config().map_name, "test_map");
}

TEST(PlayTestServer, DoubleStartReturnsFalse) {
    PlayTestServer server;
    EXPECT_TRUE(server.start());
    EXPECT_FALSE(server.start());
}

TEST(PlayTestServer, Stop) {
    PlayTestServer server;
    server.start();
    server.stop();
    EXPECT_EQ(server.state(), PlayTestState::Stopped);
}

TEST(PlayTestServer, PauseAndResume) {
    PlayTestServer server;
    server.start();
    EXPECT_TRUE(server.pause());
    EXPECT_EQ(server.state(), PlayTestState::Paused);
    EXPECT_TRUE(server.resume());
    EXPECT_EQ(server.state(), PlayTestState::Running);
}

TEST(PlayTestServer, PauseWhenNotRunningReturnsFalse) {
    PlayTestServer server;
    EXPECT_FALSE(server.pause());
}

TEST(PlayTestServer, ResumeWhenNotPausedReturnsFalse) {
    PlayTestServer server;
    server.start();
    EXPECT_FALSE(server.resume());
}

TEST(PlayTestServer, AddPlayer) {
    PlayTestServer server;
    server.start();
    UUID id = server.add_player("Player1", true);
    EXPECT_FALSE(id.is_nil());
    EXPECT_EQ(server.player_count(), 1u);
}

TEST(PlayTestServer, AddPlayerWhenNotRunningReturnsNil) {
    PlayTestServer server;
    UUID id = server.add_player("Player1");
    EXPECT_TRUE(id.is_nil());
}

TEST(PlayTestServer, AddPlayerMaxCapacity) {
    PlayTestServer server;
    PlayTestConfig config;
    config.max_players = 2;
    server.start(config);

    EXPECT_FALSE(server.add_player("P1").is_nil());
    EXPECT_FALSE(server.add_player("P2").is_nil());
    EXPECT_TRUE(server.add_player("P3").is_nil());  // Over capacity
}

TEST(PlayTestServer, RemovePlayer) {
    PlayTestServer server;
    server.start();
    UUID id = server.add_player("Player1");
    EXPECT_TRUE(server.remove_player(id));
    EXPECT_EQ(server.player_count(), 0u);
}

TEST(PlayTestServer, RemoveNonExistentReturnsFalse) {
    PlayTestServer server;
    server.start();
    UUID fake = UUID::generate();
    EXPECT_FALSE(server.remove_player(fake));
}

TEST(PlayTestServer, GetPlayer) {
    PlayTestServer server;
    server.start();
    UUID id = server.add_player("TestPlayer", true);
    auto player = server.get_player(id);
    ASSERT_TRUE(player.has_value());
    EXPECT_EQ(player->display_name, "TestPlayer");
    EXPECT_TRUE(player->is_host);
}

TEST(PlayTestServer, AllPlayers) {
    PlayTestServer server;
    server.start();
    server.add_player("P1");
    server.add_player("P2");
    auto players = server.all_players();
    EXPECT_EQ(players.size(), 2u);
}

TEST(PlayTestServer, Tick) {
    PlayTestServer server;
    server.start();
    server.tick(1.0f / 60.0f);
    server.tick(1.0f / 60.0f);
    EXPECT_EQ(server.tick_count(), 2u);
}

TEST(PlayTestServer, TickDoesNothingWhenPaused) {
    PlayTestServer server;
    server.start();
    server.tick(1.0f / 60.0f);
    server.pause();
    server.tick(1.0f / 60.0f);
    EXPECT_EQ(server.tick_count(), 1u);
}

TEST(PlayTestServer, StopClearsPlayers) {
    PlayTestServer server;
    server.start();
    server.add_player("P1");
    server.add_player("P2");
    server.stop();
    EXPECT_EQ(server.player_count(), 0u);
}

TEST(PlayTestServer, RestartAfterStop) {
    PlayTestServer server;
    server.start();
    server.stop();
    EXPECT_TRUE(server.start());
    EXPECT_EQ(server.state(), PlayTestState::Running);
    EXPECT_EQ(server.tick_count(), 0u);
}
