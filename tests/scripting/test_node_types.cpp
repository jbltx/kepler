#include <gtest/gtest.h>
#include "kepler/scripting/node_types.hpp"
#include <algorithm>

using namespace kepler::scripting;

TEST(NodeTypeRegistry, RegisterAndFind) {
    NodeTypeRegistry registry;
    NodeTypeDesc desc;
    desc.type_name = "test/node";
    desc.category = "test";
    desc.default_inputs = {{0, "In", PinType::Float, PinDirection::Input}};
    desc.default_outputs = {{0, "Out", PinType::Float, PinDirection::Output}};

    registry.register_type(desc);
    EXPECT_EQ(registry.type_count(), 1u);

    auto found = registry.find("test/node");
    ASSERT_TRUE(found.has_value());
    EXPECT_EQ(found->type_name, "test/node");
    EXPECT_EQ(found->category, "test");
    EXPECT_EQ(found->default_inputs.size(), 1u);
    EXPECT_EQ(found->default_outputs.size(), 1u);
}

TEST(NodeTypeRegistry, FindNonexistent) {
    NodeTypeRegistry registry;
    EXPECT_FALSE(registry.find("nonexistent").has_value());
}

TEST(NodeTypeRegistry, RegisterBuiltins) {
    NodeTypeRegistry registry;
    registry.register_builtins();

    EXPECT_EQ(registry.type_count(), 13u);

    EXPECT_TRUE(registry.find("math/add").has_value());
    EXPECT_TRUE(registry.find("math/subtract").has_value());
    EXPECT_TRUE(registry.find("math/multiply").has_value());
    EXPECT_TRUE(registry.find("math/divide").has_value());
    EXPECT_TRUE(registry.find("logic/and").has_value());
    EXPECT_TRUE(registry.find("logic/or").has_value());
    EXPECT_TRUE(registry.find("logic/not").has_value());
    EXPECT_TRUE(registry.find("logic/greater_than").has_value());
    EXPECT_TRUE(registry.find("logic/less_than").has_value());
    EXPECT_TRUE(registry.find("flow/branch").has_value());
    EXPECT_TRUE(registry.find("value/constant_float").has_value());
    EXPECT_TRUE(registry.find("value/constant_int").has_value());
    EXPECT_TRUE(registry.find("value/constant_bool").has_value());
}

TEST(NodeTypeRegistry, AllTypes) {
    NodeTypeRegistry registry;
    registry.register_builtins();

    auto all = registry.all_types();
    EXPECT_EQ(all.size(), 13u);
}

TEST(NodeTypeRegistry, TypesInCategory) {
    NodeTypeRegistry registry;
    registry.register_builtins();

    auto math_types = registry.types_in_category("math");
    EXPECT_EQ(math_types.size(), 4u);

    auto logic_types = registry.types_in_category("logic");
    EXPECT_EQ(logic_types.size(), 5u);

    auto flow_types = registry.types_in_category("flow");
    EXPECT_EQ(flow_types.size(), 1u);

    auto value_types = registry.types_in_category("value");
    EXPECT_EQ(value_types.size(), 3u);

    auto empty = registry.types_in_category("nonexistent");
    EXPECT_EQ(empty.size(), 0u);
}

TEST(NodeTypeRegistry, BuiltinMathAddHasCorrectPins) {
    NodeTypeRegistry registry;
    registry.register_builtins();

    auto desc = registry.find("math/add");
    ASSERT_TRUE(desc.has_value());
    ASSERT_EQ(desc->default_inputs.size(), 2u);
    EXPECT_EQ(desc->default_inputs[0].name, "A");
    EXPECT_EQ(desc->default_inputs[0].type, PinType::Float);
    EXPECT_EQ(desc->default_inputs[1].name, "B");
    EXPECT_EQ(desc->default_inputs[1].type, PinType::Float);
    ASSERT_EQ(desc->default_outputs.size(), 1u);
    EXPECT_EQ(desc->default_outputs[0].name, "Result");
    EXPECT_EQ(desc->default_outputs[0].type, PinType::Float);
}

TEST(NodeTypeRegistry, BuiltinLogicNotHasSingleInput) {
    NodeTypeRegistry registry;
    registry.register_builtins();

    auto desc = registry.find("logic/not");
    ASSERT_TRUE(desc.has_value());
    ASSERT_EQ(desc->default_inputs.size(), 1u);
    EXPECT_EQ(desc->default_inputs[0].type, PinType::Bool);
    ASSERT_EQ(desc->default_outputs.size(), 1u);
    EXPECT_EQ(desc->default_outputs[0].type, PinType::Bool);
}

TEST(NodeTypeRegistry, BuiltinFlowBranchHasTwoOutputs) {
    NodeTypeRegistry registry;
    registry.register_builtins();

    auto desc = registry.find("flow/branch");
    ASSERT_TRUE(desc.has_value());
    ASSERT_EQ(desc->default_inputs.size(), 1u);
    EXPECT_EQ(desc->default_inputs[0].type, PinType::Bool);
    ASSERT_EQ(desc->default_outputs.size(), 2u);
}
