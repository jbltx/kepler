#include "kepler/core/memory.hpp"

namespace kepler {

LinearAllocator::LinearAllocator(std::size_t capacity)
    : capacity_(capacity), offset_(0)
{
    buffer_ = static_cast<u8*>(std::malloc(capacity));
}

LinearAllocator::~LinearAllocator() {
    std::free(buffer_);
}

LinearAllocator::LinearAllocator(LinearAllocator&& other) noexcept
    : buffer_(other.buffer_), capacity_(other.capacity_), offset_(other.offset_)
{
    other.buffer_ = nullptr;
    other.capacity_ = 0;
    other.offset_ = 0;
}

LinearAllocator& LinearAllocator::operator=(LinearAllocator&& other) noexcept {
    if (this != &other) {
        std::free(buffer_);
        buffer_ = other.buffer_;
        capacity_ = other.capacity_;
        offset_ = other.offset_;
        other.buffer_ = nullptr;
        other.capacity_ = 0;
        other.offset_ = 0;
    }
    return *this;
}

void* LinearAllocator::allocate(std::size_t size, std::size_t alignment) {
    // Align the current offset
    std::size_t aligned_offset = (offset_ + alignment - 1) & ~(alignment - 1);

    if (aligned_offset + size > capacity_) {
        return nullptr; // out of space
    }

    void* ptr = buffer_ + aligned_offset;
    offset_ = aligned_offset + size;
    return ptr;
}

void LinearAllocator::reset() {
    offset_ = 0;
}

} // namespace kepler
