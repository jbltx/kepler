#pragma once

#include <KeplerEngine/KeplerEngine_export.h>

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
            ERROR,
            NUM_LOG_PRIORITIES
        };

        static void debug(Category category, const char* fmt, ...);
        static void error(Category category, const char* fmt, ...);
        static void info(Category category, const char* fmt, ...);
        static void trace(Category category, const char* fmt, ...);
        static void warn(Category category, const char* fmt, ...);

    private:
        static void logMessage(Category category, Priority priority, const char* fmt, ...);
    };
}

#define LOG_CAT_APPLICATION KeplerEngine::Logger::Category::APPLICATION
#define LOG_CAT_ERROR KeplerEngine::Logger::Category::ERROR
#define LOG_CAT_VIDEO KeplerEngine::Logger::Category::VIDEO
#define LOG_CAT_ENGINE KeplerEngine::Logger::Category::ENGINE

#define STRING(x) #x
#define TO_STRING(x) STRING(x)
#define LOCATION __FILE__ " : " TO_STRING(__LINE__)
#define CONCAT_LOCATION(x) LOCATION " - " x

#ifndef NDEBUG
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
#else 
#define LOG_CRITICAL(...) \
    KeplerEngine::Logger::error(__VA_ARGS__)
#endif
