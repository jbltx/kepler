#include <gtest/gtest.h>
#include "kepler/daemon/session_manager.hpp"

using namespace kepler::daemon;

TEST(SessionManager, CreateSession) {
    SessionManager manager;
    EXPECT_EQ(manager.session_count(), 0u);

    std::string id = manager.create_session("/tmp/project");
    EXPECT_FALSE(id.empty());
    EXPECT_EQ(manager.session_count(), 1u);
}

TEST(SessionManager, FindSession) {
    SessionManager manager;
    std::string id = manager.create_session("/tmp/find-test");

    EditorSession* session = manager.find_session(id);
    ASSERT_NE(session, nullptr);
    EXPECT_EQ(session->id(), id);
    EXPECT_EQ(session->project_path(), "/tmp/find-test");
}

TEST(SessionManager, FindNonexistentReturnsNull) {
    SessionManager manager;
    EXPECT_EQ(manager.find_session("nonexistent"), nullptr);
}

TEST(SessionManager, DestroySession) {
    SessionManager manager;
    std::string id = manager.create_session("/tmp/destroy-test");
    EXPECT_EQ(manager.session_count(), 1u);

    EXPECT_TRUE(manager.destroy_session(id));
    EXPECT_EQ(manager.session_count(), 0u);
    EXPECT_EQ(manager.find_session(id), nullptr);
}

TEST(SessionManager, DestroyNonexistentReturnsFalse) {
    SessionManager manager;
    EXPECT_FALSE(manager.destroy_session("nonexistent"));
}

TEST(SessionManager, MultipleSessions) {
    SessionManager manager;
    std::string id1 = manager.create_session("/tmp/project-1");
    std::string id2 = manager.create_session("/tmp/project-2");
    std::string id3 = manager.create_session("/tmp/project-3");

    EXPECT_EQ(manager.session_count(), 3u);
    EXPECT_NE(id1, id2);
    EXPECT_NE(id2, id3);

    auto ids = manager.all_session_ids();
    EXPECT_EQ(ids.size(), 3u);
}

TEST(SessionManager, AllSessionIds) {
    SessionManager manager;
    std::string id1 = manager.create_session("/tmp/p1");
    std::string id2 = manager.create_session("/tmp/p2");

    auto ids = manager.all_session_ids();
    EXPECT_EQ(ids.size(), 2u);

    // Both IDs should be present (order not guaranteed).
    bool found1 = false, found2 = false;
    for (const auto& id : ids) {
        if (id == id1) found1 = true;
        if (id == id2) found2 = true;
    }
    EXPECT_TRUE(found1);
    EXPECT_TRUE(found2);
}
