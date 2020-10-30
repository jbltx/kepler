#pragma once

#include <KeplerEngine/KeplerEngine_export.h>

#include <KeplerEngine/Color.h>

#include <string>
#include <vector>

namespace KeplerEngine
{
    class KEPLER_ENGINE_EXPORT CommandBuffer
    {
    public:
        void beginSample(const std::string& sampleName);
        void clear();
        void clearRenderTarget(bool stencil, bool depth, const Color& color);
        void endSample(const std::string& sampleName);
        void release();
        std::string name();
        void setGlobalVector(int id, const Vector4& vector);
        void setGlobalVectorArray(int id, const std::vector<Vector4>& vectorArray);
        void setName(const std::string& name);
    };
} // namespace KeplerEngine
