#include "CubeRenderPipeline.h"

#include <KeplerEngine/Graphics/CommandBuffer.h>

using namespace KeplerEngine;

///////////////////////////////////////////////////////////////////////////////

void CubeRenderPipeline::render(
    RenderingContext& context, const std::vector<CameraComponent*>& cameras)
{
    for (CameraComponent* camera : cameras)
    {
        render(context, *camera);
    }

    context.submit();
}

///////////////////////////////////////////////////////////////////////////////

void CubeRenderPipeline::render(RenderingContext& context, const CameraComponent& camera)
{
    /*m_pCmdBuffer.clearRenderTarget(true, true, Color::clear());

    m_pCmdBuffer.beginSample(camera.name());

    m_pCmdBuffer.endSample(camera.name());*/

    VkCommandBuffer cmdBuf = context.currentCommandBuffer();
    Extent2D swapChainImageSize = context.swapChainImageSize();

    VkClearColorValue clearColor = { { 0.0f, 0.0f, 0.0f, 1.0f } };
    VkClearDepthStencilValue clearDS = { 1.0f, 0 };
    VkClearValue clearValues[2];
    memset(clearValues, 0, sizeof(clearValues));
    clearValues[0].color = clearColor;
    clearValues[1].depthStencil = clearDS;

    VkRenderPassBeginInfo rpBeginInfo;
    memset(&rpBeginInfo, 0, sizeof(rpBeginInfo));
    rpBeginInfo.sType = VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO;
    rpBeginInfo.renderPass = context.defaultRenderPass();
    rpBeginInfo.framebuffer = context.currentFrameBuffer();
    rpBeginInfo.renderArea.extent.width = swapChainImageSize.width();
    rpBeginInfo.renderArea.extent.height = swapChainImageSize.height();
    rpBeginInfo.clearValueCount = 2;
    rpBeginInfo.pClearValues = clearValues;
    context.beginRenderPass(cmdBuf, &rpBeginInfo, VK_SUBPASS_CONTENTS_INLINE);

    context.endRenderPass(cmdBuf);
}

///////////////////////////////////////////////////////////////////////////////

void CubeRenderPipeline::initResources()
{
}

///////////////////////////////////////////////////////////////////////////////

void CubeRenderPipeline::initSwapChainResources()
{
    //m_pCmdBuffer = new CommandBuffer();
}

///////////////////////////////////////////////////////////////////////////////

void CubeRenderPipeline::preInitResources()
{
}

///////////////////////////////////////////////////////////////////////////////

void CubeRenderPipeline::releaseResources()
{
}

///////////////////////////////////////////////////////////////////////////////

void CubeRenderPipeline::releaseSwapChainResources()
{
    //delete m_pCmdBuffer;
}
