#pragma once

#include "kepler/ugas/attribute.hpp"
#include "kepler/ugas/effect.hpp"
#include "kepler/ugas/ability.hpp"

#include <string>

namespace kepler::ugas {

/// Serializes/deserializes UGAS gameplay definitions to/from YAML.
class UGASSerializer {
public:
    /// Serialize a single attribute to YAML.
    static std::string attribute_to_yaml(const Attribute& attr);
    /// Deserialize a single attribute from YAML.
    static Attribute attribute_from_yaml(const std::string& yaml_str);

    /// Serialize an attribute set to YAML.
    static std::string attribute_set_to_yaml(const AttributeSet& set);
    /// Deserialize an attribute set from YAML.
    static AttributeSet attribute_set_from_yaml(const std::string& yaml_str);

    /// Serialize an effect to YAML.
    static std::string effect_to_yaml(const Effect& effect);
    /// Deserialize an effect from YAML.
    static Effect effect_from_yaml(const std::string& yaml_str);

    /// Serialize an ability to YAML.
    static std::string ability_to_yaml(const Ability& ability);
    /// Deserialize an ability from YAML.
    static Ability ability_from_yaml(const std::string& yaml_str);
};

} // namespace kepler::ugas
