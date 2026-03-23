#include <gtest/gtest.h>

#include "kepler/assets/version_control.hpp"
#include "kepler/core/uuid.hpp"

using namespace kepler;
using namespace kepler::assets;

TEST(VersionTracker, CommitCreatesSequentialVersions) {
    VersionTracker tracker;
    auto id = UUID::generate();

    auto v1 = tracker.commit(id, "hash_a", "Initial commit");
    auto v2 = tracker.commit(id, "hash_b", "Add normals");
    auto v3 = tracker.commit(id, "hash_c", "Fix UVs");

    EXPECT_EQ(v1, 1u);
    EXPECT_EQ(v2, 2u);
    EXPECT_EQ(v3, 3u);
}

TEST(VersionTracker, HistoryReturnsAllVersionsInOrder) {
    VersionTracker tracker;
    auto id = UUID::generate();

    tracker.commit(id, "hash_1", "v1");
    tracker.commit(id, "hash_2", "v2");
    tracker.commit(id, "hash_3", "v3");

    auto hist = tracker.history(id);
    ASSERT_EQ(hist.size(), 3u);

    EXPECT_EQ(hist[0].version_number, 1u);
    EXPECT_EQ(hist[0].content_hash, "hash_1");
    EXPECT_EQ(hist[0].message, "v1");

    EXPECT_EQ(hist[1].version_number, 2u);
    EXPECT_EQ(hist[1].content_hash, "hash_2");

    EXPECT_EQ(hist[2].version_number, 3u);
    EXPECT_EQ(hist[2].content_hash, "hash_3");
}

TEST(VersionTracker, GetVersionReturnsSpecificVersion) {
    VersionTracker tracker;
    auto id = UUID::generate();

    tracker.commit(id, "aaa", "first");
    tracker.commit(id, "bbb", "second");
    tracker.commit(id, "ccc", "third");

    auto v2 = tracker.get_version(id, 2);
    ASSERT_TRUE(v2.has_value());
    EXPECT_EQ(v2->version_number, 2u);
    EXPECT_EQ(v2->content_hash, "bbb");
    EXPECT_EQ(v2->message, "second");

    auto v_none = tracker.get_version(id, 99);
    EXPECT_FALSE(v_none.has_value());
}

TEST(VersionTracker, LatestVersion) {
    VersionTracker tracker;
    auto id = UUID::generate();

    EXPECT_FALSE(tracker.latest_version(id).has_value());

    tracker.commit(id, "h1", "first");
    EXPECT_EQ(tracker.latest_version(id).value(), 1u);

    tracker.commit(id, "h2", "second");
    EXPECT_EQ(tracker.latest_version(id).value(), 2u);
}

TEST(VersionTracker, TrackedAssetCount) {
    VersionTracker tracker;
    EXPECT_EQ(tracker.tracked_asset_count(), 0u);

    auto id1 = UUID::generate();
    auto id2 = UUID::generate();

    tracker.commit(id1, "h1", "msg1");
    EXPECT_EQ(tracker.tracked_asset_count(), 1u);

    tracker.commit(id2, "h2", "msg2");
    EXPECT_EQ(tracker.tracked_asset_count(), 2u);

    // Another commit on same asset shouldn't increase count
    tracker.commit(id1, "h3", "msg3");
    EXPECT_EQ(tracker.tracked_asset_count(), 2u);
}

TEST(VersionTracker, HistoryForUnknownAssetIsEmpty) {
    VersionTracker tracker;
    auto id = UUID::generate();
    auto hist = tracker.history(id);
    EXPECT_TRUE(hist.empty());
}
