#pragma once

#include "kepler/core/types.hpp"
#include "kepler/render/resources.hpp"

#include <string>
#include <vector>

namespace kepler::render {

enum class RenderPassType { Graphics, Compute };
enum class ResourceAccess { Read, Write, ReadWrite };

struct ResourceBinding {
    ResourceHandle handle;
    ResourceAccess access;
};

struct RenderPassDesc {
    std::string name;
    RenderPassType type = RenderPassType::Graphics;
    std::vector<ResourceBinding> inputs;
    std::vector<ResourceBinding> outputs;
};

/// The RenderGraph builds a DAG of render passes, validates dependencies,
/// and produces an execution order via topological sort.
class RenderGraph {
public:
    /// Add a render pass. Returns its index.
    u32 add_pass(const RenderPassDesc& desc);

    /// Get pass by index.
    [[nodiscard]] const RenderPassDesc& get_pass(u32 index) const;

    /// Compile the graph: validate DAG (no cycles), produce topologically
    /// sorted execution order. Returns true on success, false if there are
    /// cycles or invalid references.
    bool compile();

    /// After compile(), returns the sorted pass indices.
    [[nodiscard]] const std::vector<u32>& execution_order() const;

    /// Clear all passes and compiled state.
    void clear();

    [[nodiscard]] u32 pass_count() const;
    [[nodiscard]] bool is_compiled() const;

private:
    std::vector<RenderPassDesc> passes_;
    std::vector<u32> execution_order_;
    bool compiled_ = false;
};

} // namespace kepler::render
