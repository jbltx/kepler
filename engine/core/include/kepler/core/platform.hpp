#pragma once

#include <string>

namespace kepler {

/// Detect the current operating system at compile time.
enum class Platform {
    Windows,
    Linux,
    MacOS,
    Unknown
};

[[nodiscard]] constexpr Platform current_platform() {
#if defined(_WIN32)
    return Platform::Windows;
#elif defined(__linux__)
    return Platform::Linux;
#elif defined(__APPLE__)
    return Platform::MacOS;
#else
    return Platform::Unknown;
#endif
}

/// Return a human-readable name for the platform.
[[nodiscard]] constexpr const char* platform_name() {
    switch (current_platform()) {
        case Platform::Windows: return "Windows";
        case Platform::Linux:   return "Linux";
        case Platform::MacOS:   return "macOS";
        default:                return "Unknown";
    }
}

} // namespace kepler
