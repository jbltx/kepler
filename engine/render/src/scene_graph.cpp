#include "kepler/render/scene_graph.hpp"

#include <algorithm>

namespace kepler::render {

UUID SceneGraph::add_node(const std::string& name, const Transform& local,
                          std::optional<UUID> parent) {
    UUID id = UUID::generate();

    SceneNode node;
    node.id = id;
    node.name = name;
    node.local_transform = local;
    node.world_matrix = Mat4{1.0f};
    node.parent = parent;

    if (parent.has_value()) {
        auto it = nodes_.find(*parent);
        if (it != nodes_.end()) {
            it->second.children.push_back(id);
        }
    }

    nodes_.emplace(id, std::move(node));
    return id;
}

bool SceneGraph::remove_node(const UUID& id) {
    auto it = nodes_.find(id);
    if (it == nodes_.end()) {
        return false;
    }

    // Remove from parent's children list
    if (it->second.parent.has_value()) {
        auto parent_it = nodes_.find(*it->second.parent);
        if (parent_it != nodes_.end()) {
            auto& siblings = parent_it->second.children;
            siblings.erase(std::remove(siblings.begin(), siblings.end(), id), siblings.end());
        }
    }

    // Recursively remove children
    auto children_copy = it->second.children;
    for (const auto& child_id : children_copy) {
        remove_node(child_id);
    }

    nodes_.erase(it);
    return true;
}

SceneNode* SceneGraph::find_node(const UUID& id) {
    auto it = nodes_.find(id);
    return it != nodes_.end() ? &it->second : nullptr;
}

const SceneNode* SceneGraph::find_node(const UUID& id) const {
    auto it = nodes_.find(id);
    return it != nodes_.end() ? &it->second : nullptr;
}

void SceneGraph::update_transforms() {
    // Process all root nodes (no parent)
    for (auto& [id, node] : nodes_) {
        if (!node.parent.has_value()) {
            update_node_recursive(node, Mat4{1.0f});
        }
    }
}

std::vector<UUID> SceneGraph::root_nodes() const {
    std::vector<UUID> roots;
    for (const auto& [id, node] : nodes_) {
        if (!node.parent.has_value()) {
            roots.push_back(id);
        }
    }
    return roots;
}

std::size_t SceneGraph::node_count() const {
    return nodes_.size();
}

void SceneGraph::update_node_recursive(SceneNode& node, const Mat4& parent_world) {
    node.world_matrix = parent_world * node.local_transform.to_matrix();

    for (const auto& child_id : node.children) {
        auto it = nodes_.find(child_id);
        if (it != nodes_.end()) {
            update_node_recursive(it->second, node.world_matrix);
        }
    }
}

} // namespace kepler::render
