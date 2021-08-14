#pragma once

#include "../KeplerEngine_export.h"
#include <stdarg.h>
#include <iostream>
#include <fstream>
#include <sstream>
#include <cassert>
#include <stdexcept>
#include <iostream>
#include <string>

namespace KeplerEngine
{
    class KEPLER_ENGINE_EXPORT Logger
    {
    public:

        enum class Category
        {
            APPLICATION = 0,
            ERROR,
            ASSERT,
            SYSTEM,
            AUDIO,
            VIDEO,
            RENDER,
            INPUT,
            TEST,

            ENGINE = 19,
            GAME
        };

        enum class Priority
        {
            VERBOSE = 1,
            DEBUG,
            INFO,
            WARN,
            ERR,
            NUM_LOG_PRIORITIES
        };

        static void debug(Category category, const char* fmt, ...) noexcept;
        static void error(Category category, const char* fmt, ...) noexcept;
        static void info(Category category, const char* fmt, ...) noexcept;
        static void trace(Category category, const char* fmt, ...) noexcept;
        static void warn(Category category, const char* fmt, ...) noexcept;

    private:
        static void init() noexcept;
        static void logMessageV(Category category, Priority priority, const char* fmt, va_list ap) noexcept;

        friend class Application;
    };
}

#define LOG_CAT_APPLICATION KeplerEngine::Logger::Category::APPLICATION
#define LOG_CAT_ERROR KeplerEngine::Logger::Category::ERROR
#define LOG_CAT_VIDEO KeplerEngine::Logger::Category::VIDEO
#define LOG_CAT_ENGINE KeplerEngine::Logger::Category::ENGINE

#define STRING(x) #x
#define TO_STRING(x) STRING(x)
#define LOCATION __FILE__ ":" TO_STRING(__LINE__)

#if NDEBUG
#define CONCAT_LOCATION(x) x "\n"
#else 
#define CONCAT_LOCATION(x) LOCATION " - " x "\n"
#endif

#define LogDebug(cat, msg) \
    KeplerEngine::Logger::debug(cat, CONCAT_LOCATION(msg))
#define LogDebugFormat(cat, fmt, ...) \
    KeplerEngine::Logger::debug(cat, CONCAT_LOCATION(fmt), __VA_ARGS__)
#define LogError(cat, msg) \
    KeplerEngine::Logger::error(cat, CONCAT_LOCATION(msg))
#define LogErrorFormat(cat, fmt, ...) \
    KeplerEngine::Logger::error(cat, CONCAT_LOCATION(fmt), __VA_ARGS__)
#define LogInfo(cat, msg) \
    KeplerEngine::Logger::info(cat, CONCAT_LOCATION(msg))
#define LogInfoFormat(cat, fmt, ...) \
    KeplerEngine::Logger::info(cat, CONCAT_LOCATION(fmt), __VA_ARGS__)
#define LogTrace(cat, msg) \
    KeplerEngine::Logger::trace(cat, CONCAT_LOCATION(msg))
#define LogTraceFormat(cat, fmt, ...) \
    KeplerEngine::Logger::trace(cat, CONCAT_LOCATION(fmt), __VA_ARGS__)
#define LogWarn(cat, msg) \
    KeplerEngine::Logger::warn(cat, CONCAT_LOCATION(msg))
#define LogWarnFormat(cat, fmt, ...) \
    KeplerEngine::Logger::warn(cat, CONCAT_LOCATION(fmt), __VA_ARGS__)
