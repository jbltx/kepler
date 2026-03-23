#pragma once

#include "kepler/core/types.hpp"

#include <cstddef>
#include <filesystem>
#include <string>

namespace kepler::assets {

/// Compute a hex-encoded hash string from raw data.
/// Uses FNV-1a 64-bit for simplicity (fast, deterministic, good distribution).
class ContentHash {
public:
    /// Hash raw bytes, return 16-char hex string.
    static std::string compute(const void* data, std::size_t size);

    /// Hash a string.
    static std::string compute(const std::string& content);

    /// Hash file contents.
    static std::string compute_file(const std::filesystem::path& path);
};

} // namespace kepler::assets
