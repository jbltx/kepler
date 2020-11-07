#include <KeplerEngine/Graphics/BasicRenderPipeline.h>

#include <KeplerEngine/Graphics/CommandBuffer.h>
#include <KeplerEngine/Math/Matrix4.h>
#include <KeplerEngine/Graphics/CullData.h>

#include <KeplerEngine/Math/Constants.h>

#include <math.h>

using namespace KeplerEngine;

int BasicRenderPipeline::visibleLightColorsId = 0;
int BasicRenderPipeline::visibleLightDirectionsOrPositionsId = 0;
int BasicRenderPipeline::visibleLightAttenuationsId = 0;
int BasicRenderPipeline::visibleLightSpotDirectionsId = 0;
int BasicRenderPipeline::lightIndicesOffsetAndCountID = 0;

///////////////////////////////////////////////////////////////////////////////

BasicRenderPipeline::BasicRenderPipeline()
    : IRenderPipeline()
    , m_cameraBuffer(new CommandBuffer)
    , m_cull(new CullData)
{
    visibleLightColors.resize(MAX_VISIBLE_LIGHTS);
    visibleLightDirectionsOrPositions.resize(MAX_VISIBLE_LIGHTS);
    visibleLightAttenuations.resize(MAX_VISIBLE_LIGHTS);
    visibleLightSpotDirections.resize(MAX_VISIBLE_LIGHTS);
}

///////////////////////////////////////////////////////////////////////////////

BasicRenderPipeline::~BasicRenderPipeline()
{
    m_cameraBuffer->release();
    delete m_cameraBuffer;
    delete m_cull;
}

///////////////////////////////////////////////////////////////////////////////

void BasicRenderPipeline::configureLights()
{
    for (int i = 0; i < m_cull->visibleLights.size(); i++) {
        if (i == MAX_VISIBLE_LIGHTS)
        {
            break;
        }

        const VisibleLight& light = m_cull->visibleLights.at(i);
        visibleLightColors[i] = light.finalColor;
        Vector4 attenuation = Vector4::zero();
        attenuation.w = 1;

        if (light.lightType == LightType::Directionnal)
        {
            Vector4 v = light.localToWorld.column(2);
            v.x = -v.x;
            v.y = -v.y;
            v.z = -v.z;
            visibleLightDirectionsOrPositions[i] = v;
        }
        else
        {
            visibleLightDirectionsOrPositions[i] =
                light.localToWorld.column(3);
            attenuation.x = 1.0 /
                std::max(light.range * light.range, 0.00001f);

            if (light.lightType == LightType::Spot)
            {
                Vector4 v = light.localToWorld.column(2);
                v.x = -v.x;
                v.y = -v.y;
                v.z = -v.z;
                visibleLightSpotDirections[i] = v;

                float outerRad = Deg2Rad * 0.5f * light.spotAngle;
                float outerCos = cosf(outerRad);
                float outerTan = tanf(outerRad);
                float innerCos = cosf(atanf((46. / 64.) * outerTan));
                float angleRange = std::max(innerCos - outerCos, 0.001f);
                attenuation.z = 1. / angleRange;
                attenuation.w = -outerCos * attenuation.z;
            }
        }

        visibleLightAttenuations[i] = attenuation;
    }

    /*if (m_cull.visibleLights.size() > MAX_VISIBLE_LIGHTS)
    {
        int lightIndices[] = m_cull.lightIndexMap();
        for (int i = MAX_VISIBLE_LIGHTS; i < m_cull.visibleLights.size(); i++)
        {
            lightIndices[i] = -1;
        }
        m_cull.setLightIndexMap(lightIndices);
    }*/
}

///////////////////////////////////////////////////////////////////////////////

void BasicRenderPipeline::render(
    RenderingContext& context, const std::vector<CameraComponent*>& cameras)
{
    for (CameraComponent* camera : cameras)
    {
        render(context, *camera);
    }
}

///////////////////////////////////////////////////////////////////////////////

void BasicRenderPipeline::render(
    RenderingContext& context, const CameraComponent & camera)
{
    /*
    if (!camera.tryCullData(m_cull))
    {
        return;
    }

    context.setupCamera(camera);

    if (m_cull->visibleLights.size() > 0)
    {
        configureLights();
    }
    else
    {
        m_cameraBuffer->setGlobalVector(
            lightIndicesOffsetAndCountID, Vector4::zero());
    }

    m_cameraBuffer->setName(camera.name());

    m_cameraBuffer->beginSample("Render CameraComponent");

    // push constants for lights data
    m_cameraBuffer->setGlobalVectorArray(
        visibleLightColorsId, visibleLightColors
    );
    m_cameraBuffer->setGlobalVectorArray(
        visibleLightDirectionsOrPositionsId, visibleLightDirectionsOrPositions
    );
    m_cameraBuffer->setGlobalVectorArray(
        visibleLightAttenuationsId, visibleLightAttenuations
    );
    m_cameraBuffer->setGlobalVectorArray(
        visibleLightSpotDirectionsId, visibleLightSpotDirections
    );

    // clear render target
    CameraClearFlags clearFlags = camera.clearFlags();
    m_cameraBuffer->clearRenderTarget(
        (clearFlags & CameraClearFlags::Depth),
        (clearFlags & CameraClearFlags::Color),
        camera.backgroundColor());

    // draw opaque objects
    context.drawRenderers(m_cull->visibleRenderers, 0x00, 0x7F);

    // draw skybox
    context.drawSkyBox(camera);

    // draw semi-transparent objects
    context.drawRenderers(m_cull->visibleRenderers, 0x80, 0xFF);

    m_cameraBuffer->endSample("Render CameraComponent");
    context.executeCommandBuffer(*m_cameraBuffer);
    m_cameraBuffer->clear();

    context.submit();
    */
}
