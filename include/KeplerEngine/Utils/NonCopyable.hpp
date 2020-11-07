#pragma once

#include "../KeplerEngine_export.h"

namespace KeplerEngine
{
    class KEPLER_ENGINE_EXPORT NonCopyable
    {
    protected:
        NonCopyable() = default;

        virtual ~NonCopyable() = default;

    public:
        NonCopyable(const NonCopyable&) = delete;

        NonCopyable(NonCopyable&&) = default;

        NonCopyable& operator=(const NonCopyable&) = delete;

        NonCopyable& operator=(NonCopyable&&) = default;
    };
}