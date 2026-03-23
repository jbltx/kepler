#include <gtest/gtest.h>
#include "kepler/scripting/node_graph.hpp"

using namespace kepler;
using namespace kepler::scripting;

static std::vector<Pin> make_float_inputs() {
    return {{0, "A", PinType::Float, PinDirection::Input},
            {1, "B", PinType::Float, PinDirection::Input}};
}

static std::vector<Pin> make_float_output() {
    return {{0, "Result", PinType::Float, PinDirection::Output}};
}

TEST(NodeGraph, AddAndFindNode) {
    NodeGraph graph("test");
    auto id = graph.add_node("math/add", make_float_inputs(), make_float_output());
    EXPECT_FALSE(id.is_nil());
    EXPECT_EQ(graph.node_count(), 1u);

    auto* node = graph.find_node(id);
    ASSERT_NE(node, nullptr);
    EXPECT_EQ(node->type_name, "math/add");
    EXPECT_EQ(node->inputs.size(), 2u);
    EXPECT_EQ(node->outputs.size(), 1u);
}

TEST(NodeGraph, RemoveNode) {
    NodeGraph graph("test");
    auto id = graph.add_node("math/add", make_float_inputs(), make_float_output());
    EXPECT_EQ(graph.node_count(), 1u);

    EXPECT_TRUE(graph.remove_node(id));
    EXPECT_EQ(graph.node_count(), 0u);
    EXPECT_EQ(graph.find_node(id), nullptr);
}

TEST(NodeGraph, RemoveNodeRemovesConnections) {
    NodeGraph graph("test");
    auto a = graph.add_node("value/const", {}, make_float_output());
    auto b = graph.add_node("math/add", make_float_inputs(), make_float_output());

    EXPECT_TRUE(graph.connect(a, 0, b, 0));
    EXPECT_EQ(graph.connection_count(), 1u);

    EXPECT_TRUE(graph.remove_node(a));
    EXPECT_EQ(graph.connection_count(), 0u);
}

TEST(NodeGraph, RemoveNonexistentNodeReturnsFalse) {
    NodeGraph graph("test");
    UUID fake = UUID::generate();
    EXPECT_FALSE(graph.remove_node(fake));
}

TEST(NodeGraph, ConnectValidPins) {
    NodeGraph graph("test");
    auto a = graph.add_node("value/const", {}, make_float_output());
    auto b = graph.add_node("math/add", make_float_inputs(), make_float_output());

    EXPECT_TRUE(graph.connect(a, 0, b, 0));
    EXPECT_EQ(graph.connection_count(), 1u);
}

TEST(NodeGraph, ConnectIncompatibleTypes) {
    NodeGraph graph("test");
    auto a = graph.add_node("value/const", {},
        {{0, "Value", PinType::Bool, PinDirection::Output}});
    auto b = graph.add_node("math/add", make_float_inputs(), make_float_output());

    EXPECT_FALSE(graph.connect(a, 0, b, 0));
}

TEST(NodeGraph, ConnectAnyTypeAccepted) {
    NodeGraph graph("test");
    auto a = graph.add_node("source", {},
        {{0, "Out", PinType::Any, PinDirection::Output}});
    auto b = graph.add_node("sink",
        {{0, "In", PinType::Float, PinDirection::Input}}, {});

    EXPECT_TRUE(graph.connect(a, 0, b, 0));
}

TEST(NodeGraph, ConnectNonexistentNode) {
    NodeGraph graph("test");
    auto a = graph.add_node("value/const", {}, make_float_output());
    UUID fake = UUID::generate();

    EXPECT_FALSE(graph.connect(a, 0, fake, 0));
    EXPECT_FALSE(graph.connect(fake, 0, a, 0));
}

TEST(NodeGraph, ConnectNonexistentPin) {
    NodeGraph graph("test");
    auto a = graph.add_node("value/const", {}, make_float_output());
    auto b = graph.add_node("math/add", make_float_inputs(), make_float_output());

    EXPECT_FALSE(graph.connect(a, 99, b, 0));
}

TEST(NodeGraph, NoDuplicateConnections) {
    NodeGraph graph("test");
    auto a = graph.add_node("value/const", {}, make_float_output());
    auto b = graph.add_node("math/add", make_float_inputs(), make_float_output());

    EXPECT_TRUE(graph.connect(a, 0, b, 0));
    EXPECT_FALSE(graph.connect(a, 0, b, 0));
}

TEST(NodeGraph, Disconnect) {
    NodeGraph graph("test");
    auto a = graph.add_node("value/const", {}, make_float_output());
    auto b = graph.add_node("math/add", make_float_inputs(), make_float_output());

    EXPECT_TRUE(graph.connect(a, 0, b, 0));
    EXPECT_TRUE(graph.disconnect(a, 0, b, 0));
    EXPECT_EQ(graph.connection_count(), 0u);
}

TEST(NodeGraph, DisconnectNonexistent) {
    NodeGraph graph("test");
    auto a = graph.add_node("value/const", {}, make_float_output());
    auto b = graph.add_node("math/add", make_float_inputs(), make_float_output());

    EXPECT_FALSE(graph.disconnect(a, 0, b, 0));
}

TEST(NodeGraph, CycleDetection) {
    NodeGraph graph("test");
    auto a = graph.add_node("math/add", make_float_inputs(), make_float_output());
    auto b = graph.add_node("math/add", make_float_inputs(), make_float_output());

    EXPECT_TRUE(graph.connect(a, 0, b, 0));
    EXPECT_FALSE(graph.connect(b, 0, a, 0));
}

TEST(NodeGraph, SelfLoopDetected) {
    NodeGraph graph("test");
    auto a = graph.add_node("math/add", make_float_inputs(), make_float_output());
    EXPECT_TRUE(graph.would_create_cycle(a, a));
}

TEST(NodeGraph, TopologicalSort) {
    NodeGraph graph("test");
    auto a = graph.add_node("value/const", {}, make_float_output());
    auto b = graph.add_node("value/const", {}, make_float_output());
    auto c = graph.add_node("math/add", make_float_inputs(), make_float_output());

    graph.connect(a, 0, c, 0);
    graph.connect(b, 0, c, 1);

    auto order = graph.topological_sort();
    ASSERT_EQ(order.size(), 3u);

    // c must come after a and b
    auto pos_a = std::find(order.begin(), order.end(), a) - order.begin();
    auto pos_b = std::find(order.begin(), order.end(), b) - order.begin();
    auto pos_c = std::find(order.begin(), order.end(), c) - order.begin();
    EXPECT_LT(pos_a, pos_c);
    EXPECT_LT(pos_b, pos_c);
}

TEST(NodeGraph, ValidateEmptyGraph) {
    NodeGraph graph("empty");
    EXPECT_TRUE(graph.validate());
}

TEST(NodeGraph, ValidateValidGraph) {
    NodeGraph graph("test");
    auto a = graph.add_node("value/const", {}, make_float_output());
    auto b = graph.add_node("math/add", make_float_inputs(), make_float_output());
    graph.connect(a, 0, b, 0);
    EXPECT_TRUE(graph.validate());
}

TEST(NodeGraph, Name) {
    NodeGraph graph("my_graph");
    EXPECT_EQ(graph.name(), "my_graph");
}
