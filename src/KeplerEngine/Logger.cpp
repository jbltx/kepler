#include <KeplerEngine/Logger.h>

#include <SDL2/SDL_log.h>

#include <stdio.h>

using namespace KeplerEngine;

void Logger::debug(Logger::Category category, const char *fmt, ...)
{
    va_list ap;

    va_start(ap, fmt);
    logMessage(category, Priority::DEBUG, fmt, ap);
    va_end(ap);
}

void Logger::error(Logger::Category category, const char *fmt, ...)
{
    va_list ap;

    va_start(ap, fmt);
    logMessage(category, Priority::ERROR, fmt, ap);
    va_end(ap);
}

void Logger::info(Logger::Category category, const char *fmt, ...)
{
    va_list ap;

    va_start(ap, fmt);
    logMessage(category, Priority::INFO, fmt, ap);
    va_end(ap);
}

void Logger::trace(Logger::Category category, const char *fmt, ...)
{
    va_list ap;

    va_start(ap, fmt);
    logMessage(category, Priority::VERBOSE, fmt, ap);
    va_end(ap);
}

void Logger::warn(Logger::Category category, const char *fmt, ...)
{
    va_list ap;

    va_start(ap, fmt);
    logMessage(category, Priority::WARN, fmt, ap);
    va_end(ap);
}

void Logger::logMessage(Logger::Category category, Logger::Priority priority, const char *fmt, ...)
{
    va_list ap;
    va_start(ap, fmt);
    SDL_LogMessage(static_cast<int>(category), static_cast<SDL_LogPriority>(priority), fmt, ap);
    va_end(ap);
}