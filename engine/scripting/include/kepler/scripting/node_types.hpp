#pragma once
#include "kepler/scripting/node_graph.hpp"
#include <functional>
#include <optional>

namespace kepler::scripting {

/// Descriptor for a registered node type.
struct NodeTypeDesc {
    std::string type_name;
    std::string category;
    std::vector<Pin> default_inputs;
    std::vector<Pin> default_outputs;
};

/// Registry of all available node types.
class NodeTypeRegistry {
public:
    /// Register a new node type.
    void register_type(const NodeTypeDesc& desc);

    /// Get a node type descriptor by name.
    std::optional<NodeTypeDesc> find(const std::string& type_name) const;

    /// Get all registered type names.
    std::vector<std::string> all_types() const;

    /// Get all types in a specific category.
    std::vector<std::string> types_in_category(const std::string& category) const;

    /// Register all built-in node types (math, logic, flow control).
    void register_builtins();

    std::size_t type_count() const { return types_.size(); }

private:
    std::unordered_map<std::string, NodeTypeDesc> types_;
};

} // namespace kepler::scripting
