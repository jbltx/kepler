#include "kepler/ugas/ugas_serializer.hpp"

#include <yaml-cpp/yaml.h>
#include <sstream>

namespace kepler::ugas {

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

namespace {

std::string duration_policy_to_string(DurationPolicy p) {
    switch (p) {
        case DurationPolicy::Instant:  return "Instant";
        case DurationPolicy::Duration: return "Duration";
        case DurationPolicy::Infinite: return "Infinite";
    }
    return "Instant";
}

DurationPolicy duration_policy_from_string(const std::string& s) {
    if (s == "Duration") return DurationPolicy::Duration;
    if (s == "Infinite") return DurationPolicy::Infinite;
    return DurationPolicy::Instant;
}

std::string modifier_op_to_string(ModifierOp op) {
    switch (op) {
        case ModifierOp::Add:      return "Add";
        case ModifierOp::Multiply: return "Multiply";
        case ModifierOp::Override: return "Override";
    }
    return "Add";
}

ModifierOp modifier_op_from_string(const std::string& s) {
    if (s == "Multiply") return ModifierOp::Multiply;
    if (s == "Override") return ModifierOp::Override;
    return ModifierOp::Add;
}

std::string trigger_to_string(AbilityTrigger t) {
    switch (t) {
        case AbilityTrigger::OnInput: return "OnInput";
        case AbilityTrigger::OnEvent: return "OnEvent";
        case AbilityTrigger::Passive: return "Passive";
    }
    return "OnInput";
}

AbilityTrigger trigger_from_string(const std::string& s) {
    if (s == "OnEvent") return AbilityTrigger::OnEvent;
    if (s == "Passive") return AbilityTrigger::Passive;
    return AbilityTrigger::OnInput;
}

YAML::Node modifier_to_node(const Modifier& m) {
    YAML::Node node;
    node["attribute"] = m.attribute_name;
    node["op"] = modifier_op_to_string(m.op);
    node["value"] = m.value;
    return node;
}

Modifier modifier_from_node(const YAML::Node& node) {
    Modifier m;
    m.attribute_name = node["attribute"].as<std::string>();
    m.op = modifier_op_from_string(node["op"].as<std::string>());
    m.value = node["value"].as<f32>();
    return m;
}

YAML::Node effect_to_node(const Effect& effect) {
    YAML::Node node;
    node["name"] = effect.name;
    node["duration_policy"] = duration_policy_to_string(effect.duration_policy);
    node["duration"] = effect.duration;

    for (const auto& mod : effect.modifiers) {
        node["modifiers"].push_back(modifier_to_node(mod));
    }

    for (const auto& tag : effect.tags) {
        node["tags"].push_back(tag);
    }

    return node;
}

Effect effect_from_node(const YAML::Node& node) {
    Effect effect;
    effect.name = node["name"].as<std::string>();
    effect.duration_policy = duration_policy_from_string(
        node["duration_policy"].as<std::string>("Instant"));
    effect.duration = node["duration"].as<f32>(0.0f);

    if (node["modifiers"]) {
        for (const auto& mod_node : node["modifiers"]) {
            effect.modifiers.push_back(modifier_from_node(mod_node));
        }
    }

    if (node["tags"]) {
        for (const auto& tag_node : node["tags"]) {
            effect.tags.push_back(tag_node.as<std::string>());
        }
    }

    return effect;
}

std::string emit_yaml(const YAML::Node& node) {
    YAML::Emitter emitter;
    emitter << node;
    return emitter.c_str();
}

} // anonymous namespace

// ---------------------------------------------------------------------------
// Attribute
// ---------------------------------------------------------------------------

std::string UGASSerializer::attribute_to_yaml(const Attribute& attr) {
    YAML::Node node;
    node["name"] = attr.name;
    node["base_value"] = attr.base_value;
    node["min_value"] = attr.min_value;
    node["max_value"] = attr.max_value;
    return emit_yaml(node);
}

Attribute UGASSerializer::attribute_from_yaml(const std::string& yaml_str) {
    YAML::Node node = YAML::Load(yaml_str);
    Attribute attr;
    attr.name = node["name"].as<std::string>();
    attr.base_value = node["base_value"].as<f32>();
    attr.current_value = attr.base_value;
    attr.min_value = node["min_value"].as<f32>(0.0f);
    attr.max_value = node["max_value"].as<f32>(100.0f);
    return attr;
}

// ---------------------------------------------------------------------------
// AttributeSet
// ---------------------------------------------------------------------------

std::string UGASSerializer::attribute_set_to_yaml(const AttributeSet& set) {
    YAML::Node node;
    node["name"] = set.name();

    for (const auto& attr_name : set.all_names()) {
        auto attr = set.get(attr_name);
        if (!attr.has_value()) continue;

        YAML::Node attr_node;
        attr_node["name"] = attr->name;
        attr_node["base_value"] = attr->base_value;
        attr_node["min_value"] = attr->min_value;
        attr_node["max_value"] = attr->max_value;
        node["attributes"].push_back(attr_node);
    }

    return emit_yaml(node);
}

AttributeSet UGASSerializer::attribute_set_from_yaml(const std::string& yaml_str) {
    YAML::Node node = YAML::Load(yaml_str);
    AttributeSet set(node["name"].as<std::string>());

    if (node["attributes"]) {
        for (const auto& attr_node : node["attributes"]) {
            Attribute attr;
            attr.name = attr_node["name"].as<std::string>();
            attr.base_value = attr_node["base_value"].as<f32>();
            attr.current_value = attr.base_value;
            attr.min_value = attr_node["min_value"].as<f32>(0.0f);
            attr.max_value = attr_node["max_value"].as<f32>(100.0f);
            set.add(attr);
        }
    }

    return set;
}

// ---------------------------------------------------------------------------
// Effect
// ---------------------------------------------------------------------------

std::string UGASSerializer::effect_to_yaml(const Effect& effect) {
    return emit_yaml(effect_to_node(effect));
}

Effect UGASSerializer::effect_from_yaml(const std::string& yaml_str) {
    YAML::Node node = YAML::Load(yaml_str);
    return effect_from_node(node);
}

// ---------------------------------------------------------------------------
// Ability
// ---------------------------------------------------------------------------

std::string UGASSerializer::ability_to_yaml(const Ability& ability) {
    YAML::Node node;
    node["name"] = ability.name;
    node["trigger"] = trigger_to_string(ability.trigger);
    node["cooldown_duration"] = ability.cooldown_duration;

    for (const auto& tag : ability.required_tags) {
        node["required_tags"].push_back(tag);
    }
    for (const auto& tag : ability.blocked_by_tags) {
        node["blocked_by_tags"].push_back(tag);
    }
    for (const auto& effect : ability.effects) {
        node["effects"].push_back(effect_to_node(effect));
    }

    return emit_yaml(node);
}

Ability UGASSerializer::ability_from_yaml(const std::string& yaml_str) {
    YAML::Node node = YAML::Load(yaml_str);
    Ability ability;
    ability.name = node["name"].as<std::string>();
    ability.trigger = trigger_from_string(node["trigger"].as<std::string>("OnInput"));
    ability.cooldown_duration = node["cooldown_duration"].as<f32>(0.0f);

    if (node["required_tags"]) {
        for (const auto& tag_node : node["required_tags"]) {
            ability.required_tags.push_back(tag_node.as<std::string>());
        }
    }
    if (node["blocked_by_tags"]) {
        for (const auto& tag_node : node["blocked_by_tags"]) {
            ability.blocked_by_tags.push_back(tag_node.as<std::string>());
        }
    }
    if (node["effects"]) {
        for (const auto& effect_node : node["effects"]) {
            ability.effects.push_back(effect_from_node(effect_node));
        }
    }

    return ability;
}

} // namespace kepler::ugas
