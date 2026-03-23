#pragma once

#include "kepler/core/types.hpp"
#include "kepler/core/uuid.hpp"
#include "kepler/core/math.hpp"

#include <optional>
#include <string>
#include <unordered_map>
#include <vector>

namespace kepler::render {

/// A scene node representing a spatial entity in the render hierarchy.
struct SceneNode {
    UUID id;
    std::string name;
    Transform local_transform;
    Mat4 world_matrix{1.0f};
    std::vector<UUID> children;
    std::optional<UUID> parent;
};

/// Manages spatial hierarchy for rendering.
class SceneGraph {
public:
    UUID add_node(const std::string& name, const Transform& local,
                  std::optional<UUID> parent = std::nullopt);

    bool remove_node(const UUID& id);

    [[nodiscard]] SceneNode* find_node(const UUID& id);
    [[nodiscard]] const SceneNode* find_node(const UUID& id) const;

    /// Recompute all world matrices from local transforms.
    void update_transforms();

    /// Get root nodes (nodes without parents).
    [[nodiscard]] std::vector<UUID> root_nodes() const;

    [[nodiscard]] std::size_t node_count() const;

private:
    std::unordered_map<UUID, SceneNode> nodes_;

    void update_node_recursive(SceneNode& node, const Mat4& parent_world);
};

} // namespace kepler::render
