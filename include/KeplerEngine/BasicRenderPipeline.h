#pragma once

#include <KeplerEngine/IRenderPipeline.h>

namespace KeplerEngine
{
    class KEPLER_ENGINE_EXPORT BasicRenderPipeline : public IRenderPipeline
    {
    public:
        BasicRenderPipeline();
        virtual ~BasicRenderPipeline();
        
        virtual void render(
            RenderingContext& context, const std::vector<Camera*>& cameras) override;

    protected:
        virtual void configureLights();

        void render(RenderingContext& context, const Camera& camera);

        class CommandBuffer* m_cameraBuffer;
        class CullData* m_cull;

        static constexpr int MAX_VISIBLE_LIGHTS = 4;

        static int visibleLightColorsId;
        static int visibleLightDirectionsOrPositionsId;
        static int visibleLightAttenuationsId;
        static int visibleLightSpotDirectionsId;
        static int lightIndicesOffsetAndCountID;

        std::vector<Vector4> visibleLightColors;
        std::vector<Vector4> visibleLightDirectionsOrPositions;
        std::vector<Vector4> visibleLightAttenuations;
        std::vector<Vector4> visibleLightSpotDirections;
    };
}
