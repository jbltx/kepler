#pragma once

#include <KeplerEngine/KeplerEngine_export.h>

#include <cstdint>

namespace KeplerEngine {
    
    class KEPLER_ENGINE_EXPORT Time
    {
    public:
        
        static float deltaTime();
        
        static uint32_t frameCount();
        
        static float realTimeSinceStartup();
        
        static float time();
        
    private:
        static void addFrameTimestamp();
        
        static float s_deltaTime;
        static uint32_t s_frameCount;
        static float s_realTimeSinceStartup;
        static float s_time;

        friend class Application;
    };
}
