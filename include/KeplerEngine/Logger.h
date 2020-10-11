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
            CRITICAL,
            NUM_LOG_PRIORITIES
        };

        static void critical(const char* filename, int line, Category category, const char* fmt, ...);
        static void debug(const char* filename, int line, Category category, const char* fmt, ...);
        static void logMessage(const char* filename, int line, Category category, Priority priority, const char* fmt, ...);
    };
}

#ifndef NDEBUG
#define LOG_CRITICAL(...) \
    KeplerEngine::Logger::critical(__FILE__, __LINE__, __VA_ARGS__)
#else 
#define LOG_CRITICAL(...) \
    KeplerEngine::Logger::critical(nullptr, -1, __VA_ARGS__)
#endif