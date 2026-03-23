#include <gtest/gtest.h>
#include "kepler/daemon/session.hpp"

using namespace kepler::daemon;

TEST(EditorSession, ConstructWithId) {
    EditorSession session("test-123");
    EXPECT_EQ(session.id(), "test-123");
    EXPECT_FALSE(session.is_initialized());
    EXPECT_TRUE(session.project_path().empty());
}

TEST(EditorSession, InitializeAndShutdown) {
    EditorSession session("init-test");
    EXPECT_TRUE(session.initialize("/tmp/test-project"));
    EXPECT_TRUE(session.is_initialized());
    EXPECT_EQ(session.project_path(), "/tmp/test-project");

    session.shutdown();
    EXPECT_FALSE(session.is_initialized());
}

TEST(EditorSession, DoubleInitializeFails) {
    EditorSession session("double-init");
    EXPECT_TRUE(session.initialize("/tmp/project-a"));
    EXPECT_FALSE(session.initialize("/tmp/project-b"));
}

TEST(EditorSession, ProcessMessageForwardsToMCP) {
    EditorSession session("mcp-test");
    session.initialize("/tmp/mcp-project");

    std::string msg = R"({"jsonrpc":"2.0","method":"scene.query","params":{},"id":1})";
    std::string response = session.process_message(msg);
    EXPECT_FALSE(response.empty());
    EXPECT_NE(response.find("jsonrpc"), std::string::npos);
}

TEST(EditorSession, DestructorCleansUp) {
    // Session should shut down cleanly when destroyed while initialized.
    {
        EditorSession session("destructor-test");
        session.initialize("/tmp/destructor-project");
        EXPECT_TRUE(session.is_initialized());
    }
    // No crash or leak expected.
}
