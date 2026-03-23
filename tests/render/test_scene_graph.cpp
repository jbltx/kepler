#include <gtest/gtest.h>
#include "kepler/render/scene_graph.hpp"

using namespace kepler::render;
using namespace kepler;

TEST(SceneGraph, AddAndFindNode) {
    SceneGraph sg;
    EXPECT_EQ(sg.node_count(), 0u);

    Transform t;
    t.position = {1.0f, 2.0f, 3.0f};
    UUID id = sg.add_node("Root", t);

    EXPECT_EQ(sg.node_count(), 1u);

    const SceneNode* node = sg.find_node(id);
    ASSERT_NE(node, nullptr);
    EXPECT_EQ(node->name, "Root");
    EXPECT_NEAR(node->local_transform.position.x, 1.0f, 1e-6f);
}

TEST(SceneGraph, RemoveNode) {
    SceneGraph sg;
    Transform t;
    UUID id = sg.add_node("Node", t);
    EXPECT_EQ(sg.node_count(), 1u);

    EXPECT_TRUE(sg.remove_node(id));
    EXPECT_EQ(sg.node_count(), 0u);
    EXPECT_EQ(sg.find_node(id), nullptr);

    // Removing again should return false
    EXPECT_FALSE(sg.remove_node(id));
}

TEST(SceneGraph, ParentChildHierarchy) {
    SceneGraph sg;
    Transform t;

    UUID parent_id = sg.add_node("Parent", t);
    UUID child_id = sg.add_node("Child", t, parent_id);

    EXPECT_EQ(sg.node_count(), 2u);

    const SceneNode* parent = sg.find_node(parent_id);
    ASSERT_NE(parent, nullptr);
    ASSERT_EQ(parent->children.size(), 1u);
    EXPECT_EQ(parent->children[0], child_id);

    const SceneNode* child = sg.find_node(child_id);
    ASSERT_NE(child, nullptr);
    ASSERT_TRUE(child->parent.has_value());
    EXPECT_EQ(*child->parent, parent_id);
}

TEST(SceneGraph, RemoveParentRemovesChildren) {
    SceneGraph sg;
    Transform t;

    UUID parent_id = sg.add_node("Parent", t);
    UUID child_id = sg.add_node("Child", t, parent_id);
    EXPECT_EQ(sg.node_count(), 2u);

    EXPECT_TRUE(sg.remove_node(parent_id));
    EXPECT_EQ(sg.node_count(), 0u);
    EXPECT_EQ(sg.find_node(child_id), nullptr);
}

TEST(SceneGraph, UpdateTransformsPropagates) {
    SceneGraph sg;

    Transform parent_t;
    parent_t.position = {10.0f, 0.0f, 0.0f};
    UUID parent_id = sg.add_node("Parent", parent_t);

    Transform child_t;
    child_t.position = {5.0f, 0.0f, 0.0f};
    UUID child_id = sg.add_node("Child", child_t, parent_id);

    sg.update_transforms();

    const SceneNode* parent = sg.find_node(parent_id);
    ASSERT_NE(parent, nullptr);
    // Parent world position should be (10, 0, 0)
    EXPECT_NEAR(parent->world_matrix[3][0], 10.0f, 1e-5f);
    EXPECT_NEAR(parent->world_matrix[3][1], 0.0f, 1e-5f);
    EXPECT_NEAR(parent->world_matrix[3][2], 0.0f, 1e-5f);

    const SceneNode* child = sg.find_node(child_id);
    ASSERT_NE(child, nullptr);
    // Child world position should be parent(10) + local(5) = (15, 0, 0)
    EXPECT_NEAR(child->world_matrix[3][0], 15.0f, 1e-5f);
    EXPECT_NEAR(child->world_matrix[3][1], 0.0f, 1e-5f);
    EXPECT_NEAR(child->world_matrix[3][2], 0.0f, 1e-5f);
}

TEST(SceneGraph, RootNodesReturnsNodesWithoutParents) {
    SceneGraph sg;
    Transform t;

    UUID root1 = sg.add_node("Root1", t);
    UUID root2 = sg.add_node("Root2", t);
    sg.add_node("Child1", t, root1);

    auto roots = sg.root_nodes();
    EXPECT_EQ(roots.size(), 2u);

    bool has_root1 = std::find(roots.begin(), roots.end(), root1) != roots.end();
    bool has_root2 = std::find(roots.begin(), roots.end(), root2) != roots.end();
    EXPECT_TRUE(has_root1);
    EXPECT_TRUE(has_root2);
}
