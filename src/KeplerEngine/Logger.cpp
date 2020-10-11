#include <KeplerEngine/Logger.h>

#include <SDL2/SDL_log.h>

#include <stdio.h>

using namespace KeplerEngine;

void Logger::critical(const char* filename, int line, Logger::Category category, const char* fmt, ...)
{
    va_list ap;

    va_start(ap, fmt);
    logMessage(filename, line, category, Priority::CRITICAL, fmt, ap);
    va_end(ap);
}

void Logger::debug(const char* filename, int line, Category category, const char* fmt, ...)
{
    va_list ap;

    va_start(ap, fmt);
    logMessage(filename, line, category, Priority::DEBUG, fmt, ap);
    va_end(ap);
}

void Logger::logMessage(const char* filename, int line, Category category, Priority priority, const char* fmt, ...)
{
    va_list ap;

#ifndef NDEBUG

    char *message = SDL_stack_alloc(char, SDL_MAX_LOG_MESSAGE);
    SDL_snprintf(message, SDL_MAX_LOG_MESSAGE, "%s:%d - %s", filename, line, fmt);

    va_start(ap, fmt);
    SDL_LogMessage(static_cast<int>(category), static_cast<SDL_LogPriority>(priority), message, ap);

#else

    SDL_LogMessage(static_cast<int>(category), static_cast<SDL_LogPriority>(priority), fmt, ap);

#endif

    va_end(ap);

    SDL_stack_free(message);
}