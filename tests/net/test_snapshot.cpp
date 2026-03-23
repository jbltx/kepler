#include <gtest/gtest.h>
#include "kepler/net/snapshot.hpp"

using namespace kepler;
using namespace kepler::net;

static EntityState make_entity(const UUID& id, float x, float y, float z) {
    EntityState e;
    e.entity_id = id;
    e.transform.position = Vec3(x, y, z);
    e.is_alive = true;
    return e;
}

TEST(SnapshotManager, StoreAndRetrieve) {
    SnapshotManager mgr;
    Snapshot s;
    s.tick = 1;
    s.timestamp = 0.016f;
    mgr.store(s);

    auto result = mgr.get(1);
    ASSERT_TRUE(result.has_value());
    EXPECT_EQ(result->tick, 1u);
    EXPECT_EQ(mgr.snapshot_count(), 1u);
}

TEST(SnapshotManager, LatestReturnsNewest) {
    SnapshotManager mgr;
    Snapshot s1; s1.tick = 1;
    Snapshot s2; s2.tick = 2;
    Snapshot s3; s3.tick = 3;
    mgr.store(s1);
    mgr.store(s2);
    mgr.store(s3);

    auto latest = mgr.latest();
    ASSERT_TRUE(latest.has_value());
    EXPECT_EQ(latest->tick, 3u);
}

TEST(SnapshotManager, HistoryLimitEvictsOldest) {
    SnapshotManager mgr;
    mgr.set_history_size(3);

    for (u32 i = 1; i <= 5; ++i) {
        Snapshot s; s.tick = i;
        mgr.store(s);
    }

    EXPECT_EQ(mgr.snapshot_count(), 3u);
    EXPECT_FALSE(mgr.get(1).has_value());
    EXPECT_FALSE(mgr.get(2).has_value());
    EXPECT_TRUE(mgr.get(3).has_value());
    EXPECT_TRUE(mgr.get(5).has_value());
}

TEST(SnapshotManager, ComputeDeltaFindsChanges) {
    SnapshotManager mgr;
    auto id1 = UUID::generate();
    auto id2 = UUID::generate();

    Snapshot s1;
    s1.tick = 1;
    s1.entities.push_back(make_entity(id1, 0, 0, 0));
    s1.entities.push_back(make_entity(id2, 1, 1, 1));
    mgr.store(s1);

    Snapshot s2;
    s2.tick = 2;
    s2.entities.push_back(make_entity(id1, 5, 5, 5)); // changed
    s2.entities.push_back(make_entity(id2, 1, 1, 1)); // unchanged
    mgr.store(s2);

    auto delta = mgr.compute_delta(1, 2);
    ASSERT_TRUE(delta.has_value());
    EXPECT_EQ(delta->from_tick, 1u);
    EXPECT_EQ(delta->to_tick, 2u);
    EXPECT_GE(delta->changed.size(), 1u); // at least id1 changed
}

TEST(SnapshotManager, ComputeDeltaFindsDestroyed) {
    SnapshotManager mgr;
    auto id1 = UUID::generate();
    auto id2 = UUID::generate();

    Snapshot s1;
    s1.tick = 1;
    s1.entities.push_back(make_entity(id1, 0, 0, 0));
    s1.entities.push_back(make_entity(id2, 1, 1, 1));
    mgr.store(s1);

    Snapshot s2;
    s2.tick = 2;
    s2.entities.push_back(make_entity(id1, 0, 0, 0)); // id2 destroyed
    mgr.store(s2);

    auto delta = mgr.compute_delta(1, 2);
    ASSERT_TRUE(delta.has_value());
    EXPECT_EQ(delta->destroyed.size(), 1u);
    EXPECT_EQ(delta->destroyed[0], id2);
}

TEST(SnapshotManager, ApplyDelta) {
    auto id1 = UUID::generate();

    Snapshot base;
    base.tick = 1;
    base.entities.push_back(make_entity(id1, 0, 0, 0));

    SnapshotDelta delta;
    delta.from_tick = 1;
    delta.to_tick = 2;
    delta.changed.push_back(make_entity(id1, 10, 20, 30));

    auto result = SnapshotManager::apply_delta(base, delta);
    EXPECT_EQ(result.tick, 2u);
    ASSERT_EQ(result.entities.size(), 1u);
    EXPECT_FLOAT_EQ(result.entities[0].transform.position.x, 10.0f);
}

TEST(SnapshotManager, EmptyReturnsNullopt) {
    SnapshotManager mgr;
    EXPECT_FALSE(mgr.latest().has_value());
    EXPECT_FALSE(mgr.get(1).has_value());
}

TEST(SnapshotManager, ComputeDeltaMissingTickReturnsNullopt) {
    SnapshotManager mgr;
    Snapshot s; s.tick = 1;
    mgr.store(s);
    EXPECT_FALSE(mgr.compute_delta(1, 99).has_value());
}
