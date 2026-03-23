#include <gtest/gtest.h>
#include "kepler/assets/hot_reload.hpp"

using namespace kepler::assets;
using namespace kepler;

// --- FileWatcher tests ---

TEST(FileWatcher, WatchDirectory) {
    FileWatcher watcher;
    EXPECT_TRUE(watcher.watch("/test/assets"));
    EXPECT_EQ(watcher.watched_count(), 1u);
    EXPECT_TRUE(watcher.is_watching("/test/assets"));
}

TEST(FileWatcher, WatchDuplicateReturnsFalse) {
    FileWatcher watcher;
    EXPECT_TRUE(watcher.watch("/test/assets"));
    EXPECT_FALSE(watcher.watch("/test/assets"));
    EXPECT_EQ(watcher.watched_count(), 1u);
}

TEST(FileWatcher, UnwatchDirectory) {
    FileWatcher watcher;
    watcher.watch("/test/assets");
    EXPECT_TRUE(watcher.unwatch("/test/assets"));
    EXPECT_EQ(watcher.watched_count(), 0u);
    EXPECT_FALSE(watcher.is_watching("/test/assets"));
}

TEST(FileWatcher, UnwatchNonExistentReturnsFalse) {
    FileWatcher watcher;
    EXPECT_FALSE(watcher.unwatch("/nonexistent"));
}

TEST(FileWatcher, PollReturnsInjectedChanges) {
    FileWatcher watcher;
    FileChangeEvent event;
    event.path = "/test/texture.png";
    event.type = FileChangeType::Modified;
    event.timestamp = 12345;

    watcher.inject_change(event);
    auto changes = watcher.poll();
    ASSERT_EQ(changes.size(), 1u);
    EXPECT_EQ(changes[0].path, "/test/texture.png");
    EXPECT_EQ(changes[0].type, FileChangeType::Modified);
}

TEST(FileWatcher, PollClearsPending) {
    FileWatcher watcher;
    FileChangeEvent event;
    event.path = "/test/mesh.obj";
    event.type = FileChangeType::Created;

    watcher.inject_change(event);
    watcher.poll();
    auto changes = watcher.poll();
    EXPECT_TRUE(changes.empty());
}

TEST(FileWatcher, CallbackInvokedOnPoll) {
    FileWatcher watcher;
    int callback_count = 0;
    watcher.on_change([&](const FileChangeEvent&) { ++callback_count; });

    FileChangeEvent event;
    event.path = "/test/shader.glsl";
    event.type = FileChangeType::Modified;

    watcher.inject_change(event);
    watcher.poll();
    EXPECT_EQ(callback_count, 1);
}

// --- HotReloadManager tests ---

TEST(HotReloadManager, Start) {
    HotReloadManager mgr;
    EXPECT_TRUE(mgr.start("/project"));
    EXPECT_TRUE(mgr.is_running());
}

TEST(HotReloadManager, DoubleStartReturnsFalse) {
    HotReloadManager mgr;
    EXPECT_TRUE(mgr.start("/project"));
    EXPECT_FALSE(mgr.start("/project"));
}

TEST(HotReloadManager, Stop) {
    HotReloadManager mgr;
    mgr.start("/project");
    mgr.stop();
    EXPECT_FALSE(mgr.is_running());
}

TEST(HotReloadManager, PollAndReload) {
    HotReloadManager mgr;
    mgr.start("/project");

    FileChangeEvent event;
    event.path = "/project/texture.png";
    event.type = FileChangeType::Modified;
    mgr.watcher().inject_change(event);

    u32 reloaded = mgr.poll_and_reload();
    EXPECT_EQ(reloaded, 1u);
    EXPECT_EQ(mgr.reload_count(), 1u);
}

TEST(HotReloadManager, PollDoesNothingWhenStopped) {
    HotReloadManager mgr;
    FileChangeEvent event;
    event.path = "/test.png";
    event.type = FileChangeType::Modified;
    mgr.watcher().inject_change(event);

    u32 reloaded = mgr.poll_and_reload();
    EXPECT_EQ(reloaded, 0u);
}
