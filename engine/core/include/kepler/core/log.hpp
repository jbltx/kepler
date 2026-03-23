#pragma once

#include <string>
#include <string_view>

namespace kepler {

/// Severity levels for log messages.
enum class LogLevel : int {
    Trace = 0,
    Debug = 1,
    Info  = 2,
    Warn  = 3,
    Error = 4,
    Fatal = 5
};

/// Minimal logging interface. All engine subsystems log through this.
class Log {
public:
    /// Set the minimum level for output.
    static void set_level(LogLevel level);

    /// Retrieve the current minimum level.
    [[nodiscard]] static LogLevel level();

    /// Write a log entry.
    static void write(LogLevel level, std::string_view tag, std::string_view message);
};

} // namespace kepler
