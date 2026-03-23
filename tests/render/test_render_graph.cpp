#include <gtest/gtest.h>
#include "kepler/render/render_graph.hpp"

using namespace kepler::render;
using namespace kepler;

TEST(RenderGraph, AddPasses) {
    RenderGraph graph;
    EXPECT_EQ(graph.pass_count(), 0u);

    RenderPassDesc desc;
    desc.name = "PassA";
    u32 idx = graph.add_pass(desc);
    EXPECT_EQ(idx, 0u);
    EXPECT_EQ(graph.pass_count(), 1u);
    EXPECT_EQ(graph.get_pass(0).name, "PassA");
}

TEST(RenderGraph, CompileLinearChain) {
    // A writes R1, B reads R1 and writes R2, C reads R2.
    // Expected order: A → B → C
    RenderGraph graph;

    ResourceHandle r1 = 1;
    ResourceHandle r2 = 2;

    RenderPassDesc a;
    a.name = "A";
    a.outputs = {{r1, ResourceAccess::Write}};

    RenderPassDesc b;
    b.name = "B";
    b.inputs = {{r1, ResourceAccess::Read}};
    b.outputs = {{r2, ResourceAccess::Write}};

    RenderPassDesc c;
    c.name = "C";
    c.inputs = {{r2, ResourceAccess::Read}};

    graph.add_pass(a);
    graph.add_pass(b);
    graph.add_pass(c);

    EXPECT_TRUE(graph.compile());
    EXPECT_TRUE(graph.is_compiled());

    const auto& order = graph.execution_order();
    ASSERT_EQ(order.size(), 3u);
    EXPECT_EQ(order[0], 0u); // A
    EXPECT_EQ(order[1], 1u); // B
    EXPECT_EQ(order[2], 2u); // C
}

TEST(RenderGraph, CompileParallelPasses) {
    // A and B have no dependencies, both should appear in the order.
    RenderGraph graph;

    RenderPassDesc a;
    a.name = "A";
    a.outputs = {{1, ResourceAccess::Write}};

    RenderPassDesc b;
    b.name = "B";
    b.outputs = {{2, ResourceAccess::Write}};

    graph.add_pass(a);
    graph.add_pass(b);

    EXPECT_TRUE(graph.compile());
    EXPECT_TRUE(graph.is_compiled());

    const auto& order = graph.execution_order();
    ASSERT_EQ(order.size(), 2u);
    // Both passes should be present (order may vary)
    bool has_a = std::find(order.begin(), order.end(), 0u) != order.end();
    bool has_b = std::find(order.begin(), order.end(), 1u) != order.end();
    EXPECT_TRUE(has_a);
    EXPECT_TRUE(has_b);
}

TEST(RenderGraph, CompileDetectsCycles) {
    // A writes R1, B reads R1 and writes R2, A reads R2 → cycle
    RenderGraph graph;

    ResourceHandle r1 = 1;
    ResourceHandle r2 = 2;

    RenderPassDesc a;
    a.name = "A";
    a.inputs = {{r2, ResourceAccess::Read}};
    a.outputs = {{r1, ResourceAccess::Write}};

    RenderPassDesc b;
    b.name = "B";
    b.inputs = {{r1, ResourceAccess::Read}};
    b.outputs = {{r2, ResourceAccess::Write}};

    graph.add_pass(a);
    graph.add_pass(b);

    EXPECT_FALSE(graph.compile());
    EXPECT_FALSE(graph.is_compiled());
}

TEST(RenderGraph, ClearResetsState) {
    RenderGraph graph;

    RenderPassDesc desc;
    desc.name = "Pass";
    graph.add_pass(desc);
    EXPECT_TRUE(graph.compile());
    EXPECT_TRUE(graph.is_compiled());
    EXPECT_EQ(graph.pass_count(), 1u);

    graph.clear();
    EXPECT_EQ(graph.pass_count(), 0u);
    EXPECT_FALSE(graph.is_compiled());
    EXPECT_TRUE(graph.execution_order().empty());
}

TEST(RenderGraph, EmptyGraphCompiles) {
    RenderGraph graph;
    EXPECT_TRUE(graph.compile());
    EXPECT_TRUE(graph.is_compiled());
    EXPECT_TRUE(graph.execution_order().empty());
}
