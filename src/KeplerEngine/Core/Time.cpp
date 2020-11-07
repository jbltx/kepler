#include <KeplerEngine/Core/Time.h>

#include <chrono>

using namespace KeplerEngine;
typedef std::chrono::high_resolution_clock StdClock;

float Time::s_deltaTime = 0;
uint32_t Time::s_frameCount = 0;
static StdClock::time_point g_previousEpochTimestamp = StdClock::now();
float Time::s_realTimeSinceStartup = 0;
float Time::s_time = 0;

///////////////////////////////////////////////////////////////////////////////

void Time::addFrameTimestamp()
{
    auto now = StdClock::now();
    
    std::chrono::duration<float> delta = now - g_previousEpochTimestamp;
    s_deltaTime = delta.count();
    
    s_realTimeSinceStartup += s_deltaTime;
    
    if (s_frameCount == 0)
        s_deltaTime = 0;
    
    s_time += s_deltaTime;
    
    s_frameCount++;
    
    g_previousEpochTimestamp = now;
}

///////////////////////////////////////////////////////////////////////////////

float Time::time()
{
    return s_time;
}

///////////////////////////////////////////////////////////////////////////////

float Time::realTimeSinceStartup()
{
    return s_realTimeSinceStartup;
}

///////////////////////////////////////////////////////////////////////////////

uint32_t Time::frameCount()
{
    return s_frameCount;
}

///////////////////////////////////////////////////////////////////////////////

float Time::deltaTime()
{
    return s_deltaTime;
}
