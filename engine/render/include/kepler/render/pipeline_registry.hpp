#pragma once

#include "kepler/render/vulkan_rhi.hpp"

#include <optional>
#include <string>
#include <unordered_map>

namespace kepler::render {

/// Name → PipelineHandle map populated by the host at startup, looked up by
/// SceneRenderer when binding pipelines for entities. Owns nothing — the
/// VulkanRHI owns pipeline lifetime.
class PipelineRegistry {
public:
    void register_pipeline(std::string name, PipelineHandle handle) {
        map_.insert_or_assign(std::move(name), handle);
    }

    [[nodiscard]] std::optional<PipelineHandle> get(const std::string& name) const {
        auto it = map_.find(name);
        if (it == map_.end()) return std::nullopt;
        return it->second;
    }

    [[nodiscard]] std::size_t size() const { return map_.size(); }
    void clear() { map_.clear(); }

private:
    std::unordered_map<std::string, PipelineHandle> map_;
};

} // namespace kepler::render
