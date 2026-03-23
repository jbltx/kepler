#include "kepler/ugas/attribute.hpp"

#include <algorithm>

namespace kepler::ugas {

AttributeSet::AttributeSet(std::string name)
    : name_(std::move(name))
{}

bool AttributeSet::add(const Attribute& attr) {
    auto [it, inserted] = attributes_.emplace(attr.name, attr);
    return inserted;
}

std::optional<Attribute> AttributeSet::get(const std::string& name) const {
    auto it = attributes_.find(name);
    if (it == attributes_.end()) return std::nullopt;
    return it->second;
}

bool AttributeSet::set_value(const std::string& name, f32 value) {
    auto it = attributes_.find(name);
    if (it == attributes_.end()) return false;

    auto& attr = it->second;
    attr.current_value = std::clamp(value, attr.min_value, attr.max_value);
    return true;
}

bool AttributeSet::modify(const std::string& name, f32 delta) {
    auto it = attributes_.find(name);
    if (it == attributes_.end()) return false;

    auto& attr = it->second;
    attr.current_value = std::clamp(attr.current_value + delta, attr.min_value, attr.max_value);
    return true;
}

std::vector<std::string> AttributeSet::all_names() const {
    std::vector<std::string> names;
    names.reserve(attributes_.size());
    for (const auto& [key, _] : attributes_) {
        names.push_back(key);
    }
    return names;
}

void AttributeSet::reset_to_base() {
    for (auto& [_, attr] : attributes_) {
        attr.current_value = std::clamp(attr.base_value, attr.min_value, attr.max_value);
    }
}

} // namespace kepler::ugas
