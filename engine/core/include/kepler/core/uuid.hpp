#pragma once

#include "kepler/core/types.hpp"

#include <functional>
#include <string>
#include <array>
#include <random>
#include <cstring>

namespace kepler {

/// A 128-bit universally unique identifier.
struct UUID {
    std::array<u8, 16> data{};

    /// Generate a new random (v4) UUID.
    [[nodiscard]] static UUID generate();

    /// Parse a UUID from its string representation.
    [[nodiscard]] static UUID from_string(std::string_view str);

    /// Convert to the canonical string form (xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx).
    [[nodiscard]] std::string to_string() const;

    [[nodiscard]] bool is_nil() const;

    bool operator==(const UUID& other) const = default;
    bool operator!=(const UUID& other) const = default;
    bool operator<(const UUID& other) const { return data < other.data; }
};

} // namespace kepler

template<>
struct std::hash<kepler::UUID> {
    std::size_t operator()(const kepler::UUID& uuid) const noexcept {
        std::size_t h = 0;
        for (auto byte : uuid.data) {
            h ^= std::hash<kepler::u8>{}(byte) + 0x9e3779b9 + (h << 6) + (h >> 2);
        }
        return h;
    }
};
