#include <KeplerEngine/Graphics/RenderingContext.h>

#include <KeplerEngine/Core/Logger.h>
#include <KeplerEngine/Core/FIleSystem.h>
#include <KeplerEngine/Core/Application.h>


#include <stdexcept>
#include <fstream>
#include <iostream>
#include <string>
#include <unistd.h>

#include <SDL2/SDL_rwops.h>

using namespace KeplerEngine;

///////////////////////////////////////////////////////////////////////////////

VmaAllocator RenderingContext::allocator() const
{
	return m_pAllocator;
}
void RenderingContext::copyBuffer(VkBuffer srcBuffer, VkBuffer dstBuffer, VkDeviceSize size)
{
	VkCommandBuffer commandBuffer = tempCommandBuffer();

	VkCommandBufferBeginInfo beginInfo{};
	beginInfo.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO;
	beginInfo.flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT;

	VkResult err = devFuncs()->vkBeginCommandBuffer(commandBuffer, &beginInfo);

	if (err != VK_SUCCESS)
		throw std::runtime_error("err");

	VkBufferCopy copyRegion{};
	copyRegion.size = size;
	copyRegion.srcOffset = 0;
	copyRegion.dstOffset = 0;
	devFuncs()->vkCmdCopyBuffer(commandBuffer, srcBuffer, dstBuffer, 1, &copyRegion);

	err = devFuncs()->vkEndCommandBuffer(commandBuffer);

	if (err != VK_SUCCESS)
		throw std::runtime_error("err");

	VkSubmitInfo submitInfo{};
	submitInfo.sType = VK_STRUCTURE_TYPE_SUBMIT_INFO;
	submitInfo.commandBufferCount = 1;
	submitInfo.pCommandBuffers = &commandBuffer;

	err = devFuncs()->vkQueueSubmit(graphicsQueue(), 1, &submitInfo, VK_NULL_HANDLE);

	if (err != VK_SUCCESS)
		throw std::runtime_error("err");

	err = devFuncs()->vkQueueWaitIdle(graphicsQueue());

	if (err != VK_SUCCESS)
		throw std::runtime_error("err");
}
void RenderingContext::createBuffer(
	VkDeviceSize bufferSize,
	const void* data,
	VkBufferUsageFlags bufferUsage, 
	VmaMemoryUsage memoryUsage,
	VkBuffer* buffer, VmaAllocation* bufferMemory)
{
	VkBufferCreateInfo vbInfo = { VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO };
	vbInfo.size = bufferSize;
	vbInfo.usage = VK_BUFFER_USAGE_TRANSFER_SRC_BIT;
	vbInfo.sharingMode = VK_SHARING_MODE_EXCLUSIVE;

	VmaAllocationCreateInfo vbAllocCreateInfo = {};
	vbAllocCreateInfo.usage = VMA_MEMORY_USAGE_CPU_ONLY;
	vbAllocCreateInfo.flags = VMA_ALLOCATION_CREATE_MAPPED_BIT;

	VkBuffer stagingBuffer = VK_NULL_HANDLE;
	VmaAllocation stagingBufferAlloc = VK_NULL_HANDLE;
	VmaAllocationInfo stagingBufferAllocInfo = {};

	VkResult err = vmaCreateBuffer(allocator(), &vbInfo, &vbAllocCreateInfo,
		&stagingBuffer, &stagingBufferAlloc, &stagingBufferAllocInfo);

	if (err != VK_SUCCESS)
		throw std::runtime_error("Unable to create buffer");

	if (stagingBufferAllocInfo.pMappedData == 0)
		throw std::runtime_error("No mapped data");

	if (data)
		memcpy(stagingBufferAllocInfo.pMappedData, data, bufferSize);
	else
		memset(stagingBufferAllocInfo.pMappedData, 0, bufferSize);

	vbInfo.usage = VK_BUFFER_USAGE_TRANSFER_DST_BIT;
	vbInfo.usage |= bufferUsage;
	vbAllocCreateInfo.usage = memoryUsage;
	vbAllocCreateInfo.flags = 0;

	err = vmaCreateBuffer(allocator(), &vbInfo, &vbAllocCreateInfo, buffer, bufferMemory, nullptr);

	if (err != VK_SUCCESS)
		throw std::runtime_error("Unable to create buffer");

	copyBuffer(stagingBuffer, *buffer, bufferSize);

	vmaDestroyBuffer(allocator(), stagingBuffer, stagingBufferAlloc);
}
VkShaderModule RenderingContext::createShaderModule(const std::string &filename) 
{

	/*
	std::ifstream file(filename, std::ios::ate | std::ios::binary);

	if (!file.is_open()) {
		throw std::runtime_error("failed to open file!");
	}

	size_t fileSize = (size_t)file.tellg();
	std::vector<char> code(fileSize);

	file.seekg(0);
	file.read(code.data(), fileSize);

	file.close();
	 */
    
    std::string shaderPath = FileSystem::combine({
        kApp->resourcesDirectory(),
        filename
    });
    shaderPath = FileSystem::resolve(shaderPath);
    std::cout << shaderPath << std::endl;

	std::vector<char> code;
	SDL_RWops *io = SDL_RWFromFile(filename.c_str(), "rb");

	if (io) {
		size_t fileSize = io->size(io);
		code.resize(fileSize);
		if (io->read(io, code.data(), fileSize, 1) <= 0) {
			throw std::runtime_error("unable to read shader file");
		}
		io->close(io);
	}
	else {
		throw std::runtime_error("unable to open shader file");
	}


	VkShaderModuleCreateInfo createInfo{};
	createInfo.sType = VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO;
	createInfo.codeSize = code.size();
	createInfo.pCode = reinterpret_cast<const uint32_t*>(code.data());

	VkShaderModule shaderModule;
	if (devFuncs()->vkCreateShaderModule(device(), &createInfo, nullptr, &shaderModule) != VK_SUCCESS) {
		throw std::runtime_error("failed to create shader module!");
	}

	return shaderModule;
}
int RenderingContext::currentImage() const
{
	return m_currentImage;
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
uint32_t RenderingContext::findMemoryType(uint32_t typeFilter, VkMemoryPropertyFlags properties)
{
	VkPhysicalDeviceMemoryProperties memProperties{};
	VkPhysicalDevice physicalDev = physicalDevice();
	vkGetPhysicalDeviceMemoryProperties(physicalDev, &memProperties);

	for (uint32_t i = 0; i < memProperties.memoryTypeCount; i++) {
		if ((typeFilter & (1 << i)) && (memProperties.memoryTypes[i].propertyFlags & properties) == properties) {
			return i;
		}
	}

	LogError(LOG_CAT_ENGINE, "[Rendering Context] Unable to find the required memory type");

	return uint32_t(-1);
}
VkQueue RenderingContext::graphicsQueue() const
{
	return m_pGfxQueue;
}
VkRenderPass RenderingContext::mainRenderPass() const
{
	return m_pMainRenderPass;
}
VkPhysicalDevice RenderingContext::physicalDevice() const
{
	if (m_physicalDevices.empty() || m_physicalDeviceIndex < 0)
		return VK_NULL_HANDLE;
	return m_physicalDevices[m_physicalDeviceIndex];
}
VkSurfaceFormatKHR RenderingContext::surfaceFormat() const
{
	return m_surfaceFormat;
}
uint32_t RenderingContext::swapChainImageCount() const
{
	return m_swapChainBufferCount;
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
