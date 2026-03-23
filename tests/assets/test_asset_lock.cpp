#include <gtest/gtest.h>

#include "kepler/assets/asset_lock.hpp"
#include "kepler/core/uuid.hpp"

#include <thread>

using namespace kepler;
using namespace kepler::assets;

TEST(AssetLock, AcquireAndRelease) {
    LockManager mgr;
    auto id = UUID::generate();

    EXPECT_TRUE(mgr.acquire(id, "user_a"));
    EXPECT_TRUE(mgr.is_locked(id));
    EXPECT_TRUE(mgr.release(id, "user_a"));
    EXPECT_FALSE(mgr.is_locked(id));
}

TEST(AssetLock, CannotAcquireAlreadyLocked) {
    LockManager mgr;
    auto id = UUID::generate();

    EXPECT_TRUE(mgr.acquire(id, "user_a"));
    EXPECT_FALSE(mgr.acquire(id, "user_b"));
}

TEST(AssetLock, OwnerOnlyRelease) {
    LockManager mgr;
    auto id = UUID::generate();

    EXPECT_TRUE(mgr.acquire(id, "user_a"));
    EXPECT_FALSE(mgr.release(id, "user_b"));
    EXPECT_TRUE(mgr.is_locked(id));
    EXPECT_TRUE(mgr.release(id, "user_a"));
}

TEST(AssetLock, ForceRelease) {
    LockManager mgr;
    auto id = UUID::generate();

    EXPECT_TRUE(mgr.acquire(id, "user_a"));
    mgr.force_release(id);
    EXPECT_FALSE(mgr.is_locked(id));
}

TEST(AssetLock, GetLockInfo) {
    LockManager mgr;
    auto id = UUID::generate();

    EXPECT_FALSE(mgr.get_lock(id).has_value());

    mgr.acquire(id, "user_a", std::chrono::seconds{120});
    auto info = mgr.get_lock(id);
    ASSERT_TRUE(info.has_value());
    EXPECT_EQ(info->asset_id, id);
    EXPECT_EQ(info->owner, "user_a");
    EXPECT_EQ(info->lease_duration, std::chrono::seconds{120});
}

TEST(AssetLock, IsExpiredAndCleanup) {
    LockManager mgr;
    auto id = UUID::generate();

    // Acquire with a very short lease
    EXPECT_TRUE(mgr.acquire(id, "user_a", std::chrono::seconds{0}));

    // The lock should be expired immediately (0-second lease)
    auto info = mgr.get_lock(id);
    ASSERT_TRUE(info.has_value());
    EXPECT_TRUE(info->is_expired());

    EXPECT_FALSE(mgr.is_locked(id));

    mgr.cleanup_expired();
    EXPECT_FALSE(mgr.get_lock(id).has_value());
}

TEST(AssetLock, ActiveLockCount) {
    LockManager mgr;
    auto id1 = UUID::generate();
    auto id2 = UUID::generate();
    auto id3 = UUID::generate();

    mgr.acquire(id1, "user_a");
    mgr.acquire(id2, "user_b");
    EXPECT_EQ(mgr.active_lock_count(), 2u);

    // Expired lock shouldn't count
    mgr.acquire(id3, "user_c", std::chrono::seconds{0});
    EXPECT_EQ(mgr.active_lock_count(), 2u);
}

TEST(AssetLock, AcquireExpiredLockSucceeds) {
    LockManager mgr;
    auto id = UUID::generate();

    EXPECT_TRUE(mgr.acquire(id, "user_a", std::chrono::seconds{0}));
    // Lock is expired, so another user can acquire it
    EXPECT_TRUE(mgr.acquire(id, "user_b"));
    EXPECT_TRUE(mgr.is_locked(id));
    auto info = mgr.get_lock(id);
    ASSERT_TRUE(info.has_value());
    EXPECT_EQ(info->owner, "user_b");
}
