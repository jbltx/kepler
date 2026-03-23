#pragma once
#include "kepler/core/types.hpp"
#include "kepler/core/uuid.hpp"
#include <string>
#include <vector>
#include <unordered_map>
#include <optional>

namespace kepler::scripting {

/// Data types that can flow through node pins.
enum class PinType {
    Float,
    Int,
    Bool,
    String,
    Vec3,
    Any
};

/// Direction of a pin.
enum class PinDirection { Input, Output };

/// A connection point on a node.
struct Pin {
    u32 id = 0;
    std::string name;
    PinType type = PinType::Float;
    PinDirection direction = PinDirection::Input;
};

/// A connection between two pins on different nodes.
struct Connection {
    UUID source_node;
    u32 source_pin;
    UUID target_node;
    u32 target_pin;
};

/// A single node in the visual script graph.
struct Node {
    UUID id;
    std::string type_name;
    std::vector<Pin> inputs;
    std::vector<Pin> outputs;

    float x = 0.0f;
    float y = 0.0f;

    std::unordered_map<std::string, std::string> config;
};

/// A directed acyclic graph of nodes representing a visual script.
class NodeGraph {
public:
    explicit NodeGraph(std::string name);

    /// Add a node to the graph. Returns its UUID.
    UUID add_node(const std::string& type_name,
                  const std::vector<Pin>& inputs,
                  const std::vector<Pin>& outputs);

    /// Remove a node and all its connections.
    bool remove_node(const UUID& node_id);

    /// Connect two pins. Returns false if types are incompatible or would create a cycle.
    bool connect(const UUID& src_node, u32 src_pin,
                 const UUID& dst_node, u32 dst_pin);

    /// Disconnect a specific connection.
    bool disconnect(const UUID& src_node, u32 src_pin,
                    const UUID& dst_node, u32 dst_pin);

    /// Get a node by ID.
    Node* find_node(const UUID& id);
    const Node* find_node(const UUID& id) const;

    /// Check if connecting would create a cycle (DFS-based).
    bool would_create_cycle(const UUID& from, const UUID& to) const;

    /// Topologically sort the nodes. Returns empty if graph has cycles.
    std::vector<UUID> topological_sort() const;

    /// Validate the graph (all connections valid, no cycles, type compatibility).
    bool validate() const;

    const std::string& name() const { return name_; }
    const std::vector<Connection>& connections() const { return connections_; }
    std::size_t node_count() const { return nodes_.size(); }
    std::size_t connection_count() const { return connections_.size(); }

private:
    std::string name_;
    std::unordered_map<UUID, Node> nodes_;
    std::vector<Connection> connections_;

    std::unordered_map<UUID, std::vector<UUID>> build_adjacency() const;
};

} // namespace kepler::scripting
