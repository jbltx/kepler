#pragma once

#include "kepler/core/types.hpp"

#include <cstdlib>
#include <cstring>
#include <memory>
#include <new>

namespace kepler {

/// A simple linear (bump) allocator for fast, bulk allocations.
/// Memory is freed all at once when the allocator is destroyed or reset.
class LinearAllocator {
public:
    explicit LinearAllocator(std::size_t capacity);
    ~LinearAllocator();

    LinearAllocator(const LinearAllocator&) = delete;
    LinearAllocator& operator=(const LinearAllocator&) = delete;
    LinearAllocator(LinearAllocator&& other) noexcept;
    LinearAllocator& operator=(LinearAllocator&& other) noexcept;

    /// Allocate `size` bytes with the given alignment. Returns nullptr if out of space.
    [[nodiscard]] void* allocate(std::size_t size, std::size_t alignment = alignof(std::max_align_t));

    /// Free all allocations at once.
    void reset();

    [[nodiscard]] std::size_t capacity() const { return capacity_; }
    [[nodiscard]] std::size_t used() const { return offset_; }

private:
    u8* buffer_ = nullptr;
    std::size_t capacity_ = 0;
    std::size_t offset_ = 0;
};

} // namespace kepler
