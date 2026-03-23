#include "kepler/scripting/node_graph.hpp"
#include <algorithm>
#include <stack>
#include <unordered_set>

namespace kepler::scripting {

NodeGraph::NodeGraph(std::string name) : name_(std::move(name)) {}

UUID NodeGraph::add_node(const std::string& type_name,
                         const std::vector<Pin>& inputs,
                         const std::vector<Pin>& outputs) {
    Node node;
    node.id = UUID::generate();
    node.type_name = type_name;
    node.inputs = inputs;
    node.outputs = outputs;
    UUID id = node.id;
    nodes_.emplace(id, std::move(node));
    return id;
}

bool NodeGraph::remove_node(const UUID& node_id) {
    auto it = nodes_.find(node_id);
    if (it == nodes_.end()) return false;

    // Remove all connections involving this node
    connections_.erase(
        std::remove_if(connections_.begin(), connections_.end(),
            [&](const Connection& c) {
                return c.source_node == node_id || c.target_node == node_id;
            }),
        connections_.end());

    nodes_.erase(it);
    return true;
}

bool NodeGraph::connect(const UUID& src_node, u32 src_pin,
                        const UUID& dst_node, u32 dst_pin) {
    // Check both nodes exist
    const Node* src = find_node(src_node);
    const Node* dst = find_node(dst_node);
    if (!src || !dst) return false;

    // Find source pin (must be Output)
    const Pin* s_pin = nullptr;
    for (const auto& p : src->outputs) {
        if (p.id == src_pin) { s_pin = &p; break; }
    }
    if (!s_pin || s_pin->direction != PinDirection::Output) return false;

    // Find target pin (must be Input)
    const Pin* t_pin = nullptr;
    for (const auto& p : dst->inputs) {
        if (p.id == dst_pin) { t_pin = &p; break; }
    }
    if (!t_pin || t_pin->direction != PinDirection::Input) return false;

    // Check type compatibility
    if (s_pin->type != t_pin->type &&
        s_pin->type != PinType::Any &&
        t_pin->type != PinType::Any) {
        return false;
    }

    // Check for duplicate connections
    for (const auto& c : connections_) {
        if (c.source_node == src_node && c.source_pin == src_pin &&
            c.target_node == dst_node && c.target_pin == dst_pin) {
            return false;
        }
    }

    // Check for cycles
    if (would_create_cycle(src_node, dst_node)) return false;

    connections_.push_back({src_node, src_pin, dst_node, dst_pin});
    return true;
}

bool NodeGraph::disconnect(const UUID& src_node, u32 src_pin,
                           const UUID& dst_node, u32 dst_pin) {
    auto it = std::find_if(connections_.begin(), connections_.end(),
        [&](const Connection& c) {
            return c.source_node == src_node && c.source_pin == src_pin &&
                   c.target_node == dst_node && c.target_pin == dst_pin;
        });
    if (it == connections_.end()) return false;
    connections_.erase(it);
    return true;
}

Node* NodeGraph::find_node(const UUID& id) {
    auto it = nodes_.find(id);
    return it != nodes_.end() ? &it->second : nullptr;
}

const Node* NodeGraph::find_node(const UUID& id) const {
    auto it = nodes_.find(id);
    return it != nodes_.end() ? &it->second : nullptr;
}

bool NodeGraph::would_create_cycle(const UUID& from, const UUID& to) const {
    if (from == to) return true;

    // Check if there's already a path from 'to' to 'from' in the existing graph.
    // If so, adding from->to would create a cycle.
    auto adj = build_adjacency();

    std::unordered_set<UUID> visited;
    std::stack<UUID> stack;
    stack.push(to);

    while (!stack.empty()) {
        UUID current = stack.top();
        stack.pop();

        if (current == from) return true;
        if (visited.count(current)) continue;
        visited.insert(current);

        auto it = adj.find(current);
        if (it != adj.end()) {
            for (const auto& neighbor : it->second) {
                stack.push(neighbor);
            }
        }
    }
    return false;
}

std::vector<UUID> NodeGraph::topological_sort() const {
    auto adj = build_adjacency();

    // Compute in-degrees
    std::unordered_map<UUID, u32> in_degree;
    for (const auto& [id, _] : nodes_) {
        in_degree[id] = 0;
    }
    for (const auto& c : connections_) {
        in_degree[c.target_node]++;
    }

    // Kahn's algorithm
    std::vector<UUID> queue;
    for (const auto& [id, deg] : in_degree) {
        if (deg == 0) queue.push_back(id);
    }

    std::vector<UUID> result;
    while (!queue.empty()) {
        UUID current = queue.back();
        queue.pop_back();
        result.push_back(current);

        auto it = adj.find(current);
        if (it != adj.end()) {
            for (const auto& neighbor : it->second) {
                in_degree[neighbor]--;
                if (in_degree[neighbor] == 0) {
                    queue.push_back(neighbor);
                }
            }
        }
    }

    // If we didn't visit all nodes, there's a cycle
    if (result.size() != nodes_.size()) return {};
    return result;
}

bool NodeGraph::validate() const {
    // Check all connections reference valid nodes and pins
    for (const auto& c : connections_) {
        const Node* src = find_node(c.source_node);
        const Node* dst = find_node(c.target_node);
        if (!src || !dst) return false;

        bool src_pin_found = false;
        for (const auto& p : src->outputs) {
            if (p.id == c.source_pin) { src_pin_found = true; break; }
        }
        if (!src_pin_found) return false;

        bool dst_pin_found = false;
        for (const auto& p : dst->inputs) {
            if (p.id == c.target_pin) { dst_pin_found = true; break; }
        }
        if (!dst_pin_found) return false;
    }

    // Check no cycles (topological sort succeeds)
    if (!nodes_.empty() && topological_sort().empty()) return false;

    return true;
}

std::unordered_map<UUID, std::vector<UUID>> NodeGraph::build_adjacency() const {
    std::unordered_map<UUID, std::vector<UUID>> adj;
    for (const auto& c : connections_) {
        adj[c.source_node].push_back(c.target_node);
    }
    return adj;
}

} // namespace kepler::scripting
