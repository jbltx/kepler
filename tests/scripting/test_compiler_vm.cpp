#include <gtest/gtest.h>
#include "kepler/scripting/node_graph.hpp"
#include "kepler/scripting/compiler.hpp"
#include "kepler/scripting/vm.hpp"

using namespace kepler;
using namespace kepler::scripting;

// Helper to create a constant float node
static UUID add_const_float(NodeGraph& graph, float value) {
    auto id = graph.add_node("value/constant_float", {},
        {{0, "Value", PinType::Float, PinDirection::Output}});
    graph.find_node(id)->config["value"] = std::to_string(value);
    return id;
}

// Helper to create a constant int node
static UUID add_const_int(NodeGraph& graph, int value) {
    auto id = graph.add_node("value/constant_int", {},
        {{0, "Value", PinType::Int, PinDirection::Output}});
    graph.find_node(id)->config["value"] = std::to_string(value);
    return id;
}

// Helper to create a constant bool node
static UUID add_const_bool(NodeGraph& graph, bool value) {
    auto id = graph.add_node("value/constant_bool", {},
        {{0, "Value", PinType::Bool, PinDirection::Output}});
    graph.find_node(id)->config["value"] = value ? "true" : "false";
    return id;
}

// Helper to create a math node
static UUID add_math_node(NodeGraph& graph, const std::string& op) {
    return graph.add_node(op,
        {{0, "A", PinType::Float, PinDirection::Input},
         {1, "B", PinType::Float, PinDirection::Input}},
        {{0, "Result", PinType::Float, PinDirection::Output}});
}

TEST(CompilerVM, ConstantFloatNode) {
    NodeGraph graph("const_test");
    add_const_float(graph, 42.0f);

    Compiler compiler;
    auto program = compiler.compile(graph);
    ASSERT_TRUE(program.has_value());

    VM vm;
    auto result = vm.execute(*program);
    EXPECT_FLOAT_EQ(result.as_float(), 42.0f);
}

TEST(CompilerVM, ConstantIntNode) {
    NodeGraph graph("const_int_test");
    add_const_int(graph, 7);

    Compiler compiler;
    auto program = compiler.compile(graph);
    ASSERT_TRUE(program.has_value());

    VM vm;
    auto result = vm.execute(*program);
    EXPECT_EQ(result.as_int(), 7);
}

TEST(CompilerVM, AddTwoConstants) {
    NodeGraph graph("add_test");
    auto a = add_const_float(graph, 5.0f);
    auto b = add_const_float(graph, 3.0f);
    auto add = add_math_node(graph, "math/add");

    graph.connect(a, 0, add, 0);
    graph.connect(b, 0, add, 1);

    Compiler compiler;
    auto program = compiler.compile(graph);
    ASSERT_TRUE(program.has_value());

    VM vm;
    auto result = vm.execute(*program);
    EXPECT_FLOAT_EQ(result.as_float(), 8.0f);
}

TEST(CompilerVM, SubtractTwoConstants) {
    NodeGraph graph("sub_test");
    auto a = add_const_float(graph, 10.0f);
    auto b = add_const_float(graph, 3.0f);
    auto sub = add_math_node(graph, "math/subtract");

    graph.connect(a, 0, sub, 0);
    graph.connect(b, 0, sub, 1);

    Compiler compiler;
    auto program = compiler.compile(graph);
    ASSERT_TRUE(program.has_value());

    VM vm;
    auto result = vm.execute(*program);
    EXPECT_FLOAT_EQ(result.as_float(), 7.0f);
}

TEST(CompilerVM, ChainOfOperations) {
    // (2 * 3) + 1 = 7
    NodeGraph graph("chain_test");
    auto two = add_const_float(graph, 2.0f);
    auto three = add_const_float(graph, 3.0f);
    auto one = add_const_float(graph, 1.0f);

    auto mul = add_math_node(graph, "math/multiply");
    auto add = add_math_node(graph, "math/add");

    graph.connect(two, 0, mul, 0);
    graph.connect(three, 0, mul, 1);
    graph.connect(mul, 0, add, 0);
    graph.connect(one, 0, add, 1);

    Compiler compiler;
    auto program = compiler.compile(graph);
    ASSERT_TRUE(program.has_value());

    VM vm;
    auto result = vm.execute(*program);
    EXPECT_FLOAT_EQ(result.as_float(), 7.0f);
}

TEST(CompilerVM, BooleanAndFalse) {
    NodeGraph graph("and_test");
    auto t = add_const_bool(graph, true);
    auto f = add_const_bool(graph, false);

    auto and_node = graph.add_node("logic/and",
        {{0, "A", PinType::Bool, PinDirection::Input},
         {1, "B", PinType::Bool, PinDirection::Input}},
        {{0, "Result", PinType::Bool, PinDirection::Output}});

    graph.connect(t, 0, and_node, 0);
    graph.connect(f, 0, and_node, 1);

    Compiler compiler;
    auto program = compiler.compile(graph);
    ASSERT_TRUE(program.has_value());

    VM vm;
    auto result = vm.execute(*program);
    EXPECT_FALSE(result.as_bool());
}

TEST(CompilerVM, BooleanOrTrue) {
    NodeGraph graph("or_test");
    auto t = add_const_bool(graph, true);
    auto f = add_const_bool(graph, false);

    auto or_node = graph.add_node("logic/or",
        {{0, "A", PinType::Bool, PinDirection::Input},
         {1, "B", PinType::Bool, PinDirection::Input}},
        {{0, "Result", PinType::Bool, PinDirection::Output}});

    graph.connect(t, 0, or_node, 0);
    graph.connect(f, 0, or_node, 1);

    Compiler compiler;
    auto program = compiler.compile(graph);
    ASSERT_TRUE(program.has_value());

    VM vm;
    auto result = vm.execute(*program);
    EXPECT_TRUE(result.as_bool());
}

TEST(CompilerVM, ComparisonGreaterThan) {
    NodeGraph graph("gt_test");
    auto five = add_const_float(graph, 5.0f);
    auto three = add_const_float(graph, 3.0f);

    auto gt = graph.add_node("logic/greater_than",
        {{0, "A", PinType::Float, PinDirection::Input},
         {1, "B", PinType::Float, PinDirection::Input}},
        {{0, "Result", PinType::Bool, PinDirection::Output}});

    graph.connect(five, 0, gt, 0);
    graph.connect(three, 0, gt, 1);

    Compiler compiler;
    auto program = compiler.compile(graph);
    ASSERT_TRUE(program.has_value());

    VM vm;
    auto result = vm.execute(*program);
    EXPECT_TRUE(result.as_bool());
}

TEST(CompilerVM, ComparisonLessThan) {
    NodeGraph graph("lt_test");
    auto five = add_const_float(graph, 5.0f);
    auto three = add_const_float(graph, 3.0f);

    auto lt = graph.add_node("logic/less_than",
        {{0, "A", PinType::Float, PinDirection::Input},
         {1, "B", PinType::Float, PinDirection::Input}},
        {{0, "Result", PinType::Bool, PinDirection::Output}});

    graph.connect(five, 0, lt, 0);
    graph.connect(three, 0, lt, 1);

    Compiler compiler;
    auto program = compiler.compile(graph);
    ASSERT_TRUE(program.has_value());

    VM vm;
    auto result = vm.execute(*program);
    EXPECT_FALSE(result.as_bool());
}

TEST(CompilerVM, DivisionByZero) {
    NodeGraph graph("div_zero_test");
    auto a = add_const_float(graph, 10.0f);
    auto b = add_const_float(graph, 0.0f);
    auto div = add_math_node(graph, "math/divide");

    graph.connect(a, 0, div, 0);
    graph.connect(b, 0, div, 1);

    Compiler compiler;
    auto program = compiler.compile(graph);
    ASSERT_TRUE(program.has_value());

    VM vm;
    auto result = vm.execute(*program);
    EXPECT_FLOAT_EQ(result.as_float(), 0.0f);
}

TEST(CompilerVM, InstructionsCounted) {
    NodeGraph graph("count_test");
    add_const_float(graph, 1.0f);

    Compiler compiler;
    auto program = compiler.compile(graph);
    ASSERT_TRUE(program.has_value());

    VM vm;
    vm.execute(*program);
    EXPECT_GT(vm.instructions_executed(), 0u);
}

TEST(CompilerVM, EmptyGraphCompiles) {
    NodeGraph graph("empty");

    Compiler compiler;
    auto program = compiler.compile(graph);
    ASSERT_TRUE(program.has_value());
    EXPECT_EQ(program->instructions.size(), 1u); // just Halt
}

TEST(CompilerVM, BooleanNot) {
    NodeGraph graph("not_test");
    auto t = add_const_bool(graph, true);

    auto not_node = graph.add_node("logic/not",
        {{0, "Input", PinType::Bool, PinDirection::Input}},
        {{0, "Result", PinType::Bool, PinDirection::Output}});

    graph.connect(t, 0, not_node, 0);

    Compiler compiler;
    auto program = compiler.compile(graph);
    ASSERT_TRUE(program.has_value());

    VM vm;
    auto result = vm.execute(*program);
    EXPECT_FALSE(result.as_bool());
}
