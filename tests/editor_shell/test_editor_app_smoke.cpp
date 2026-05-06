#include <gtest/gtest.h>
#include "kepler/editor/editor_app.hpp"

using kepler::editor::EditorApp;
using kepler::editor::EditorAppConfig;

TEST(EditorAppSmoke, HeadlessInitShutdown) {
    EditorApp app;
    EditorAppConfig cfg;
    cfg.headless = true;
    cfg.project_name = "smoke";

    ASSERT_TRUE(app.initialize(cfg));
    EXPECT_TRUE(app.is_initialized());
    EXPECT_EQ(app.window(), nullptr);

    app.shutdown();
    EXPECT_FALSE(app.is_initialized());
}

TEST(EditorAppSmoke, HeadlessTicksRun) {
    EditorApp app;
    EditorAppConfig cfg;
    cfg.headless = true;

    ASSERT_TRUE(app.initialize(cfg));
    for (int i = 0; i < 8; ++i) {
        EXPECT_TRUE(app.tick());
    }
    app.request_quit();
    EXPECT_FALSE(app.tick());
}

TEST(EditorAppSmoke, DoubleInitFails) {
    EditorApp app;
    EditorAppConfig cfg;
    cfg.headless = true;

    ASSERT_TRUE(app.initialize(cfg));
    EXPECT_FALSE(app.initialize(cfg));
    app.shutdown();
}

TEST(EditorAppSmoke, DestructorCleansUp) {
    {
        EditorApp app;
        EditorAppConfig cfg;
        cfg.headless = true;
        ASSERT_TRUE(app.initialize(cfg));
        // ~EditorApp() must call shutdown; no leak/segv.
    }
    SUCCEED();
}
