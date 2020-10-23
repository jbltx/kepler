#include <KeplerEngine/Logger.h>

#include <SDL2/SDL_log.h>

#include <stdio.h>

#if WIN32
#include <Windows.h>
#endif

using namespace KeplerEngine;

///////////////////////////////////////////////////////////////////////////////

[[maybe_unused]] static void logOutputFunction(void* userdata, int category, SDL_LogPriority priority, const char* message) noexcept
{
#if WIN32 
    OutputDebugString(message);
#endif
}

///////////////////////////////////////////////////////////////////////////////

void Logger::debug(Logger::Category category, const char *fmt, ...) noexcept
{
    va_list ap;

    va_start(ap, fmt);
    logMessageV(category, Priority::DEBUG, fmt, ap);
    va_end(ap);
}

///////////////////////////////////////////////////////////////////////////////

void Logger::error(Logger::Category category, const char *fmt, ...) noexcept
{
    va_list ap;

    va_start(ap, fmt);
    logMessageV(category, Priority::ERR, fmt, ap);
    va_end(ap);
}

///////////////////////////////////////////////////////////////////////////////
 
void Logger::info(Logger::Category category, const char *fmt, ...) noexcept
{
    va_list ap;

    va_start(ap, fmt);
    logMessageV(category, Priority::INFO, fmt, ap);
    va_end(ap);
}

///////////////////////////////////////////////////////////////////////////////

void Logger::trace(Logger::Category category, const char *fmt, ...) noexcept
{
    va_list ap;

    va_start(ap, fmt);
    logMessageV(category, Priority::VERBOSE, fmt, ap);
    va_end(ap);
}

///////////////////////////////////////////////////////////////////////////////

void Logger::warn(Logger::Category category, const char *fmt, ...) noexcept
{
    va_list ap;

    va_start(ap, fmt);
    logMessageV(category, Priority::WARN, fmt, ap);
    va_end(ap);
}

///////////////////////////////////////////////////////////////////////////////

void Logger::init() noexcept
{
    //SDL_LogSetOutputFunction(logOutputFunction, nullptr);
#if NDEBUG
    SDL_LogSetAllPriority(SDL_LOG_PRIORITY_INFO);
#else
    SDL_LogSetAllPriority(SDL_LOG_PRIORITY_VERBOSE);
#endif
}

///////////////////////////////////////////////////////////////////////////////
 
void Logger::logMessageV(Logger::Category category, Logger::Priority priority, const char *fmt, va_list ap) noexcept
{
    SDL_LogMessageV(static_cast<int>(category), static_cast<SDL_LogPriority>(priority), fmt, ap);
}
