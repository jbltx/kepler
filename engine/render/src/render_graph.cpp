#include "kepler/render/render_graph.hpp"

#include <algorithm>
#include <queue>
#include <unordered_map>
#include <unordered_set>
#include <vector>

namespace kepler::render {

u32 RenderGraph::add_pass(const RenderPassDesc& desc) {
    compiled_ = false;
    execution_order_.clear();
    auto index = static_cast<u32>(passes_.size());
    passes_.push_back(desc);
    return index;
}

const RenderPassDesc& RenderGraph::get_pass(u32 index) const {
    return passes_.at(index);
}

bool RenderGraph::compile() {
    compiled_ = false;
    execution_order_.clear();

    const auto n = static_cast<u32>(passes_.size());
    if (n == 0) {
        compiled_ = true;
        return true;
    }

    // Build adjacency list from resource dependencies.
    // For each resource written by a pass, any later pass that reads/read-writes
    // the same resource depends on it (and vice versa for read→write ordering).

    // Map: resource handle → list of passes that write to it
    std::unordered_map<ResourceHandle, std::vector<u32>> writers;
    for (u32 i = 0; i < n; ++i) {
        for (const auto& out : passes_[i].outputs) {
            if (out.access == ResourceAccess::Write || out.access == ResourceAccess::ReadWrite) {
                writers[out.handle].push_back(i);
            }
        }
    }

    // Build adjacency: if pass B reads a resource that pass A writes, A → B
    std::vector<std::vector<u32>> adj(n);
    std::vector<u32> in_degree(n, 0);

    for (u32 i = 0; i < n; ++i) {
        std::unordered_set<u32> added;
        for (const auto& inp : passes_[i].inputs) {
            auto it = writers.find(inp.handle);
            if (it != writers.end()) {
                for (u32 writer_pass : it->second) {
                    if (writer_pass != i && added.find(writer_pass) == added.end()) {
                        adj[writer_pass].push_back(i);
                        ++in_degree[i];
                        added.insert(writer_pass);
                    }
                }
            }
        }
    }

    // Kahn's algorithm for topological sort
    std::queue<u32> queue;
    for (u32 i = 0; i < n; ++i) {
        if (in_degree[i] == 0) {
            queue.push(i);
        }
    }

    std::vector<u32> order;
    order.reserve(n);

    while (!queue.empty()) {
        u32 current = queue.front();
        queue.pop();
        order.push_back(current);

        for (u32 neighbor : adj[current]) {
            if (--in_degree[neighbor] == 0) {
                queue.push(neighbor);
            }
        }
    }

    // If not all passes are in the order, there is a cycle
    if (order.size() != n) {
        return false;
    }

    execution_order_ = std::move(order);
    compiled_ = true;
    return true;
}

const std::vector<u32>& RenderGraph::execution_order() const {
    return execution_order_;
}

void RenderGraph::clear() {
    passes_.clear();
    execution_order_.clear();
    compiled_ = false;
}

u32 RenderGraph::pass_count() const {
    return static_cast<u32>(passes_.size());
}

bool RenderGraph::is_compiled() const {
    return compiled_;
}

} // namespace kepler::render
