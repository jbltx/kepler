#pragma once

#include "kepler/core/types.hpp"

#include <string>
#include <unordered_map>
#include <optional>
#include <vector>

namespace kepler::ugas {

/// A single gameplay attribute (e.g., Health, Mana, Stamina).
struct Attribute {
    std::string name;
    f32 base_value = 0.0f;
    f32 current_value = 0.0f;
    f32 min_value = 0.0f;
    f32 max_value = 100.0f;
};

/// A named set of attributes belonging to one entity.
class AttributeSet {
public:
    explicit AttributeSet(std::string name);

    /// Add an attribute. Returns false if an attribute with the same name exists.
    bool add(const Attribute& attr);

    /// Retrieve an attribute by name.
    [[nodiscard]] std::optional<Attribute> get(const std::string& name) const;

    /// Set the current value of an attribute, clamped to [min, max].
    bool set_value(const std::string& name, f32 value);

    /// Apply a delta to the current value.
    bool modify(const std::string& name, f32 delta);

    /// Get all attribute names.
    [[nodiscard]] std::vector<std::string> all_names() const;

    /// Reset all attributes' current_value to their base_value.
    void reset_to_base();

    [[nodiscard]] const std::string& name() const { return name_; }
    [[nodiscard]] std::size_t size() const { return attributes_.size(); }

private:
    std::string name_;
    std::unordered_map<std::string, Attribute> attributes_;
};

} // namespace kepler::ugas
