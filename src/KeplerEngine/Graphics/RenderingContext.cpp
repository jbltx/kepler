#include <KeplerEngine/Graphics/RenderingContext.h>

using namespace KeplerEngine;

///////////////////////////////////////////////////////////////////////////////

VmaAllocator RenderingContext::allocator() const
{
	return m_pAllocator;
}
VkFramebuffer RenderingContext::currentFrameBuffer() const
{
	return m_imageRes[m_currentImage].fb;
}
VkCommandBuffer RenderingContext::currentMainCommandBuffer() const
{
	return m_imageRes[m_currentImage].cmdBuf;
}
VolkDeviceTable* RenderingContext::devFuncs() const
{
	return m_pDevFuncs;
}
VkDevice RenderingContext::device() const
{
	return m_pDevice;
}
VkFormat RenderingContext::depthFormat() const
{
	return m_depthFormat;
}
VkQueue RenderingContext::graphicsQueue() const
{
	return m_pGfxQueue;
}
VkRenderPass RenderingContext::mainRenderPass() const
{
	return m_pMainRenderPass;
}
VkSurfaceFormatKHR RenderingContext::surfaceFormat() const
{
	return m_surfaceFormat;
}
VkExtent2D RenderingContext::swapChainImageSize() const
{
	return m_swapChainImageSize;
}
VkCommandBuffer RenderingContext::tempCommandBuffer() const
{
	return m_pTempCommandBuffer;
}







#ifdef UNITY_SRP
void RenderingContext::beginRenderPass(int width, int height, int samples, const std::vector<AttachmentDescriptor>& attachments, int depthAttachmentIndex)
{
}

void RenderingContext::beginSubPass(const std::vector<Color>& colors, const std::vector<int>& inputs, bool isDepthReadOnly, bool isStencilReadOnly)
{
	VkSubpassBeginInfo ii;
}

CameraComponent* RenderingContext::camera(size_t index)
{
	return nullptr;
}

size_t RenderingContext::cameraCount()
{
	return size_t(0);
}

CullingResults RenderingContext::cull(ScriptableCullingParameters* parameters)
{
	return CullingResults();
}

void RenderingContext::drawGizmos(const CameraComponent& camera, const GizmoSubset& gizmoSubset)
{
}

void RenderingContext::drawRenderers(const CullingResults& cullingResults, DrawingSettings* drawingSettings, FilteringSettings* filteringSettings, RenderStateBlock* stateBlock)
{
}

void RenderingContext::drawShadows(ShadowDrawingSettings* settings)
{
}

void RenderingContext::drawSkybox(const CameraComponent& camera)
{
}

void RenderingContext::drawUIOverlay(const CameraComponent& camera)
{
}

void RenderingContext::drawWireOverlay(const CameraComponent& camera)
{
}

void RenderingContext::endRenderPass()
{
}

void RenderingContext::endSubPass()
{
}

void RenderingContext::executeCommandBuffer(const CommandBuffer& commandBuffer)
{
}

void RenderingContext::setupCameraProperties(const CameraComponent& camera)
{
}

void RenderingContext::submit()
{

}

///////////////////////////////////////////////////////////////////////////////

void RenderingContext::validate()
{
}

#endif