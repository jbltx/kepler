#include "kepler/assets/content_hash.hpp"

#include <fstream>
#include <iomanip>
#include <sstream>

namespace kepler::assets {

namespace {

constexpr u64 FNV_OFFSET_BASIS = 14695981039346656037ULL;
constexpr u64 FNV_PRIME = 1099511628211ULL;

std::string to_hex(u64 value) {
    std::ostringstream oss;
    oss << std::hex << std::setfill('0') << std::setw(16) << value;
    return oss.str();
}

} // namespace

std::string ContentHash::compute(const void* data, std::size_t size) {
    u64 hash = FNV_OFFSET_BASIS;
    const auto* bytes = static_cast<const u8*>(data);
    for (std::size_t i = 0; i < size; ++i) {
        hash ^= static_cast<u64>(bytes[i]);
        hash *= FNV_PRIME;
    }
    return to_hex(hash);
}

std::string ContentHash::compute(const std::string& content) {
    return compute(content.data(), content.size());
}

std::string ContentHash::compute_file(const std::filesystem::path& path) {
    std::ifstream file(path, std::ios::binary);
    if (!file) {
        return {};
    }
    std::string contents((std::istreambuf_iterator<char>(file)),
                         std::istreambuf_iterator<char>());
    return compute(contents);
}

} // namespace kepler::assets
