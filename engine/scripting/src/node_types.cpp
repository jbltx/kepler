#include "kepler/scripting/node_types.hpp"

namespace kepler::scripting {

void NodeTypeRegistry::register_type(const NodeTypeDesc& desc) {
    types_[desc.type_name] = desc;
}

std::optional<NodeTypeDesc> NodeTypeRegistry::find(const std::string& type_name) const {
    auto it = types_.find(type_name);
    if (it == types_.end()) return std::nullopt;
    return it->second;
}

std::vector<std::string> NodeTypeRegistry::all_types() const {
    std::vector<std::string> result;
    result.reserve(types_.size());
    for (const auto& [name, _] : types_) {
        result.push_back(name);
    }
    return result;
}

std::vector<std::string> NodeTypeRegistry::types_in_category(const std::string& category) const {
    std::vector<std::string> result;
    for (const auto& [name, desc] : types_) {
        if (desc.category == category) {
            result.push_back(name);
        }
    }
    return result;
}

void NodeTypeRegistry::register_builtins() {
    // Math operations
    register_type({"math/add", "math",
        {{0, "A", PinType::Float, PinDirection::Input},
         {1, "B", PinType::Float, PinDirection::Input}},
        {{0, "Result", PinType::Float, PinDirection::Output}}});

    register_type({"math/subtract", "math",
        {{0, "A", PinType::Float, PinDirection::Input},
         {1, "B", PinType::Float, PinDirection::Input}},
        {{0, "Result", PinType::Float, PinDirection::Output}}});

    register_type({"math/multiply", "math",
        {{0, "A", PinType::Float, PinDirection::Input},
         {1, "B", PinType::Float, PinDirection::Input}},
        {{0, "Result", PinType::Float, PinDirection::Output}}});

    register_type({"math/divide", "math",
        {{0, "A", PinType::Float, PinDirection::Input},
         {1, "B", PinType::Float, PinDirection::Input}},
        {{0, "Result", PinType::Float, PinDirection::Output}}});

    // Logic operations
    register_type({"logic/and", "logic",
        {{0, "A", PinType::Bool, PinDirection::Input},
         {1, "B", PinType::Bool, PinDirection::Input}},
        {{0, "Result", PinType::Bool, PinDirection::Output}}});

    register_type({"logic/or", "logic",
        {{0, "A", PinType::Bool, PinDirection::Input},
         {1, "B", PinType::Bool, PinDirection::Input}},
        {{0, "Result", PinType::Bool, PinDirection::Output}}});

    register_type({"logic/not", "logic",
        {{0, "Input", PinType::Bool, PinDirection::Input}},
        {{0, "Result", PinType::Bool, PinDirection::Output}}});

    register_type({"logic/greater_than", "logic",
        {{0, "A", PinType::Float, PinDirection::Input},
         {1, "B", PinType::Float, PinDirection::Input}},
        {{0, "Result", PinType::Bool, PinDirection::Output}}});

    register_type({"logic/less_than", "logic",
        {{0, "A", PinType::Float, PinDirection::Input},
         {1, "B", PinType::Float, PinDirection::Input}},
        {{0, "Result", PinType::Bool, PinDirection::Output}}});

    // Flow control
    register_type({"flow/branch", "flow",
        {{0, "Condition", PinType::Bool, PinDirection::Input}},
        {{0, "True", PinType::Bool, PinDirection::Output},
         {1, "False", PinType::Bool, PinDirection::Output}}});

    // Value constants
    register_type({"value/constant_float", "value",
        {},
        {{0, "Value", PinType::Float, PinDirection::Output}}});

    register_type({"value/constant_int", "value",
        {},
        {{0, "Value", PinType::Int, PinDirection::Output}}});

    register_type({"value/constant_bool", "value",
        {},
        {{0, "Value", PinType::Bool, PinDirection::Output}}});
}

} // namespace kepler::scripting
