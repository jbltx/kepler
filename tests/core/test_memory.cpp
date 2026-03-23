#include <gtest/gtest.h>
#include "kepler/core/memory.hpp"

TEST(LinearAllocator, AllocateAndReset) {
    kepler::LinearAllocator alloc(1024);
    EXPECT_EQ(alloc.capacity(), 1024u);
    EXPECT_EQ(alloc.used(), 0u);

    void* p = alloc.allocate(128);
    EXPECT_NE(p, nullptr);
    EXPECT_GE(alloc.used(), 128u);

    alloc.reset();
    EXPECT_EQ(alloc.used(), 0u);
}

TEST(LinearAllocator, ReturnsNullWhenFull) {
    kepler::LinearAllocator alloc(64);
    void* p1 = alloc.allocate(64);
    EXPECT_NE(p1, nullptr);

    void* p2 = alloc.allocate(1);
    EXPECT_EQ(p2, nullptr);
}

TEST(LinearAllocator, AlignmentRespected) {
    kepler::LinearAllocator alloc(256);
    (void)alloc.allocate(1);  // offset = 1

    void* p = alloc.allocate(16, 16);
    EXPECT_NE(p, nullptr);
    EXPECT_EQ(reinterpret_cast<std::uintptr_t>(p) % 16, 0u);
}

TEST(LinearAllocator, MoveSemantics) {
    kepler::LinearAllocator a(512);
    (void)a.allocate(100);

    kepler::LinearAllocator b(std::move(a));
    EXPECT_EQ(b.capacity(), 512u);
    EXPECT_GE(b.used(), 100u);
    EXPECT_EQ(a.capacity(), 0u);
}
