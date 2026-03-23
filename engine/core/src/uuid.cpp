#include "kepler/core/uuid.hpp"

#include <iomanip>
#include <sstream>
#include <stdexcept>

namespace kepler {

UUID UUID::generate() {
    static thread_local std::mt19937_64 rng{std::random_device{}()};
    UUID uuid;

    // Fill with random bytes
    std::uniform_int_distribution<int> dist(0, 255);
    for (auto& byte : uuid.data) {
        byte = static_cast<u8>(dist(rng));
    }

    // Set version 4 (bits 4-7 of byte 6)
    uuid.data[6] = static_cast<u8>((uuid.data[6] & 0x0F) | 0x40);
    // Set variant 1 (bits 6-7 of byte 8)
    uuid.data[8] = static_cast<u8>((uuid.data[8] & 0x3F) | 0x80);

    return uuid;
}

UUID UUID::from_string(std::string_view str) {
    UUID uuid;

    // Expect format: xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx (36 chars)
    if (str.size() != 36) {
        throw std::invalid_argument("Invalid UUID string length");
    }

    std::size_t byte_idx = 0;
    for (std::size_t i = 0; i < str.size(); ++i) {
        if (str[i] == '-') continue;

        if (byte_idx >= 16) {
            throw std::invalid_argument("Invalid UUID string format");
        }

        auto hex_char_to_nibble = [](char c) -> u8 {
            if (c >= '0' && c <= '9') return static_cast<u8>(c - '0');
            if (c >= 'a' && c <= 'f') return static_cast<u8>(c - 'a' + 10);
            if (c >= 'A' && c <= 'F') return static_cast<u8>(c - 'A' + 10);
            throw std::invalid_argument("Invalid hex character in UUID");
        };

        u8 hi = hex_char_to_nibble(str[i]);
        u8 lo = hex_char_to_nibble(str[++i]);
        uuid.data[byte_idx++] = static_cast<u8>((hi << 4) | lo);
    }

    return uuid;
}

std::string UUID::to_string() const {
    static const char hex[] = "0123456789abcdef";
    std::string result;
    result.reserve(36);

    for (std::size_t i = 0; i < 16; ++i) {
        if (i == 4 || i == 6 || i == 8 || i == 10) {
            result += '-';
        }
        result += hex[(data[i] >> 4) & 0x0F];
        result += hex[data[i] & 0x0F];
    }
    return result;
}

bool UUID::is_nil() const {
    for (auto byte : data) {
        if (byte != 0) return false;
    }
    return true;
}

} // namespace kepler
