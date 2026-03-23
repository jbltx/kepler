#include <gtest/gtest.h>
#include "kepler/net/prediction.hpp"

using namespace kepler;
using namespace kepler::net;

TEST(PredictionManager, RecordAndRetrieveInput) {
    PredictionManager mgr;
    InputRecord input;
    input.tick = 10;
    input.input_flags = 0x0F;
    input.move_direction = Vec3(1, 0, 0);
    input.timestamp = 0.5f;

    mgr.record_input(10, input);

    auto result = mgr.get_input(10);
    ASSERT_TRUE(result.has_value());
    EXPECT_EQ(result->tick, 10u);
    EXPECT_EQ(result->input_flags, 0x0Fu);
    EXPECT_FLOAT_EQ(result->move_direction.x, 1.0f);
    EXPECT_EQ(mgr.input_count(), 1u);
}

TEST(PredictionManager, GetNonExistentInputReturnsNullopt) {
    PredictionManager mgr;
    EXPECT_FALSE(mgr.get_input(999).has_value());
}

TEST(PredictionManager, StorePredictionAndConfirmCorrect) {
    PredictionManager mgr;
    auto id = UUID::generate();

    Transform predicted;
    predicted.position = Vec3(10, 20, 30);

    mgr.store_prediction(id, 5, predicted);

    Transform server_state;
    server_state.position = Vec3(10, 20, 30);

    bool correct = mgr.confirm_state(id, 5, server_state, 0.01f);
    EXPECT_TRUE(correct);
}

TEST(PredictionManager, ConfirmStateReturnsFalseOnDivergence) {
    PredictionManager mgr;
    auto id = UUID::generate();

    Transform predicted;
    predicted.position = Vec3(10, 20, 30);
    mgr.store_prediction(id, 5, predicted);

    Transform server_state;
    server_state.position = Vec3(100, 200, 300); // way off

    bool correct = mgr.confirm_state(id, 5, server_state, 0.01f);
    EXPECT_FALSE(correct);
}

TEST(PredictionManager, UnconfirmedTicksCount) {
    PredictionManager mgr;
    auto id = UUID::generate();

    Transform t;
    t.position = Vec3(1, 2, 3);

    mgr.store_prediction(id, 1, t);
    mgr.store_prediction(id, 2, t);
    mgr.store_prediction(id, 3, t);

    EXPECT_EQ(mgr.unconfirmed_ticks(id), 3u);

    // Confirm tick 2 — should remove ticks 1 and 2
    mgr.confirm_state(id, 2, t, 100.0f);
    EXPECT_EQ(mgr.unconfirmed_ticks(id), 1u); // only tick 3 remains
}

TEST(PredictionManager, DiscardBeforeRemovesOldInputs) {
    PredictionManager mgr;
    InputRecord input;
    for (u32 i = 1; i <= 10; ++i) {
        input.tick = i;
        mgr.record_input(i, input);
    }
    EXPECT_EQ(mgr.input_count(), 10u);

    mgr.discard_before(6);
    EXPECT_EQ(mgr.input_count(), 5u);
    EXPECT_FALSE(mgr.get_input(5).has_value());
    EXPECT_TRUE(mgr.get_input(6).has_value());
}

TEST(PredictionManager, LastConfirmedTick) {
    PredictionManager mgr;
    auto id = UUID::generate();

    EXPECT_FALSE(mgr.last_confirmed_tick(id).has_value());

    Transform t;
    mgr.store_prediction(id, 10, t);
    mgr.confirm_state(id, 10, t, 100.0f);

    auto confirmed = mgr.last_confirmed_tick(id);
    ASSERT_TRUE(confirmed.has_value());
    EXPECT_EQ(*confirmed, 10u);
}
