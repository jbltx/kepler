#include <gtest/gtest.h>

#include "kepler/assets/content_hash.hpp"

#include <filesystem>
#include <fstream>

using namespace kepler::assets;

TEST(ContentHash, ConsistentHash) {
    std::string data = "hello world";
    auto hash1 = ContentHash::compute(data);
    auto hash2 = ContentHash::compute(data);
    EXPECT_EQ(hash1, hash2);
    EXPECT_EQ(hash1.size(), 16u);
}

TEST(ContentHash, DifferentInputsDifferentHashes) {
    auto hash1 = ContentHash::compute("hello");
    auto hash2 = ContentHash::compute("world");
    EXPECT_NE(hash1, hash2);
}

TEST(ContentHash, EmptyInputProducesValidHash) {
    auto hash = ContentHash::compute(std::string(""));
    EXPECT_EQ(hash.size(), 16u);
    EXPECT_FALSE(hash.empty());
}

TEST(ContentHash, RawBytesMatchStringOverload) {
    std::string data = "test data";
    auto hash_str = ContentHash::compute(data);
    auto hash_raw = ContentHash::compute(data.data(), data.size());
    EXPECT_EQ(hash_str, hash_raw);
}

TEST(ContentHash, ComputeFileWorks) {
    auto tmp_path = std::filesystem::temp_directory_path() / "kepler_hash_test.bin";
    {
        std::ofstream out(tmp_path, std::ios::binary);
        out << "file content for hashing";
    }

    auto file_hash = ContentHash::compute_file(tmp_path);
    auto string_hash = ContentHash::compute("file content for hashing");
    EXPECT_EQ(file_hash, string_hash);

    std::filesystem::remove(tmp_path);
}

TEST(ContentHash, ComputeFileNonexistentReturnsEmpty) {
    auto hash = ContentHash::compute_file("/tmp/kepler_nonexistent_hash_file.bin");
    EXPECT_TRUE(hash.empty());
}
