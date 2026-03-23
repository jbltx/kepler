#include "kepler/core/log.hpp"

#include <iostream>
#include <mutex>

namespace kepler {

namespace {
    LogLevel g_min_level = LogLevel::Info;
    std::mutex g_log_mutex;

    const char* level_label(LogLevel level) {
        switch (level) {
            case LogLevel::Trace: return "TRACE";
            case LogLevel::Debug: return "DEBUG";
            case LogLevel::Info:  return "INFO ";
            case LogLevel::Warn:  return "WARN ";
            case LogLevel::Error: return "ERROR";
            case LogLevel::Fatal: return "FATAL";
            default: return "?????";
        }
    }
} // anonymous namespace

void Log::set_level(LogLevel level) {
    std::lock_guard lock(g_log_mutex);
    g_min_level = level;
}

LogLevel Log::level() {
    std::lock_guard lock(g_log_mutex);
    return g_min_level;
}

void Log::write(LogLevel level, std::string_view tag, std::string_view message) {
    {
        std::lock_guard lock(g_log_mutex);
        if (level < g_min_level) return;
    }

    auto& out = (level >= LogLevel::Error) ? std::cerr : std::cout;
    out << "[" << level_label(level) << "] [" << tag << "] " << message << "\n";
}

} // namespace kepler
