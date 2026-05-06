#include <gtest/gtest.h>
#include "kepler/render/pipeline_registry.hpp"

using kepler::render::PipelineRegistry;
using kepler::render::PipelineHandle;

TEST(PipelineRegistry, RegisterAndLookup) {
    PipelineRegistry r;
    EXPECT_FALSE(r.get("missing").has_value());

    r.register_pipeline("triangle", PipelineHandle{42});
    auto h = r.get("triangle");
    ASSERT_TRUE(h.has_value());
    EXPECT_EQ(*h, 42u);
    EXPECT_EQ(r.size(), 1u);
}

TEST(PipelineRegistry, OverwriteOnReregister) {
    PipelineRegistry r;
    r.register_pipeline("p", 1);
    r.register_pipeline("p", 7);
    EXPECT_EQ(*r.get("p"), 7u);
    EXPECT_EQ(r.size(), 1u);
}

TEST(PipelineRegistry, ClearEmptiesMap) {
    PipelineRegistry r;
    r.register_pipeline("a", 1);
    r.register_pipeline("b", 2);
    r.clear();
    EXPECT_EQ(r.size(), 0u);
    EXPECT_FALSE(r.get("a").has_value());
}
