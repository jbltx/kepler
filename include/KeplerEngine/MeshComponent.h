#pragma once

#if 0

#include "IComponent.h"

#include "VulkanInstance.h"

#include <vector>
#include <cstdint>

namespace KeplerEngine
{
	class KEEPLER_ENGINE_EXPORT Buffer
	{
	public:
		explicit Buffer(size_t size)
			: m_buffer(VK_NULL_HANDLE)
			, m_size(0)
		{
			if (!create(size))
			{
				throw std::runtime_exception("Unable to create Buffer object");
			}
		}

		static void create(VkDeviceSize size, VkBufferUsageFlags usage, VkMemoryPropertyFlags properties, VkBuffer& buffer, VkDeviceMemory& bufferMemory) {
		    VkBufferCreateInfo bufferInfo{};
		    bufferInfo.sType = VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO;
		    bufferInfo.size = size;
		    bufferInfo.usage = usage;
		    bufferInfo.sharingMode = VK_SHARING_MODE_EXCLUSIVE;
		
		    if (vkCreateBuffer(device, &bufferInfo, nullptr, &buffer) != VK_SUCCESS) {
		        throw std::runtime_error("failed to create buffer!");
		    }
		
		    VkMemoryRequirements memRequirements;
		    vkGetBufferMemoryRequirements(device, buffer, &memRequirements);
		
		    VkMemoryAllocateInfo allocInfo{};
		    allocInfo.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO;
		    allocInfo.allocationSize = memRequirements.size;
		    allocInfo.memoryTypeIndex = findMemoryType(memRequirements.memoryTypeBits, properties);
		
		    if (vkAllocateMemory(device, &allocInfo, nullptr, &bufferMemory) != VK_SUCCESS) {
		        throw std::runtime_error("failed to allocate buffer memory!");
		    }
		
		    vkBindBufferMemory(device, buffer, bufferMemory, 0);
		}

		void destroy(VkDevice device)
		{
			vkDestroyBuffer(device, nullptr);
		}
	
		VkBuffer buffer() const;
		void* data() const;
		int memory() const;
		size_t size() const;		

	private:
		VkBuffer m_buffer;
		size_t m_size;		
	};

	class KEPLER_ENGINE_EXPORT Vertex
	{
	public:
		float pX, pY, pZ;
		float nX, nY, nZ;
		float tU, tV;	

		static VkVertexInputBindingDescription getBindingDescription() {
	        VkVertexInputBindingDescription bindingDescription{};
			bindingDescription.binding = 0;
			bindingDescription.stride = sizeof(Vertex);
			bindingDescription.inputRate = VK_VERTEX_INPUT_RATE_VERTEX;
	        return bindingDescription;
		}

		static std::array<VkVertexInputAttributeDescription, 3> getAttributeDescriptions()
		{
			std::array<VkVertexInputAttributeDescription, 3> descriptions{};
			descriptions[0] = { 
				.binding = 0,
				.location = 0,
				.format = VK_FORMAT_R32G32B32_SFLOAT,
				.offset = offsetof(Vertex, pX),
			};
			descriptions[1] = { 
				.binding = 0,
				.location = 1,
				.format = VK_FORMAT_R32G32B32_SFLOAT,
				.offset = offsetof(Vertex, nX),
			};
			descriptions[2] = { 
				.binding = 0,
				.location = 2,
				.format = VK_FORMAT_R32G32_SFLOAT,
				.offset = offsetof(Vertex, tU),
			};
		}

		// in createGraphicsPipeline() 
		{
			// define bindings
			auto bindingDescription = Vertex::getBindingDescription();
			auto attributeDescriptions = Vertex::getAttributeDescriptions();

			VkPipelineVertexInputStateCreateInfo vertexInputInfo = { VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO  };
			
			vertexInputInfo.vertexBindingDescriptionCount = 1;
			vertexInputInfo.vertexAttributeDescriptionCount = static_cast<uint32_t>(attributeDescriptions.size());
			vertexInputInfo.pVertexBindingDescriptions = &bindingDescription;
			vertexInputInfo.pVertexAttributeDescriptions = attributeDescriptions.data();

			// create buffers
			Buffer vertexBuffer = 
			
		}
	};
	
    class KEPLER_ENGINE_EXPORT MeshComponent : public IComponent
    {
    public:
    	std::vector<Vertex> vertices;
    	std::vector<uint32_t> indices;

    	static void createVertexBuffer(VkBuffer &vertexBuffer, VkDeviceMemory &vertexBufferMemory) 
    	{
    	    VkDeviceSize bufferSize = sizeof(vertices[0]) * vertices.size();
    	    
    	    VkBuffer stagingBuffer;
    	    VkDeviceMemory stagingBufferMemory;
    	    Buffer::create(bufferSize, VK_BUFFER_USAGE_TRANSFER_SRC_BIT, VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT, stagingBuffer, stagingBufferMemory);
    	
    	    void* data;
    	    vkMapMemory(device, stagingBufferMemory, 0, bufferSize, 0, &data);
    	    {
    	    	memcpy(data, vertices.data(), (size_t) bufferSize);
    	    }
    	    vkUnmapMemory(device, stagingBufferMemory);

    	    Buffer::create(bufferSize, VK_BUFFER_USAGE_TRANSFER_DST_BIT | VK_BUFFER_USAGE_VERTEX_BUFFER_BIT, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT, vertexBuffer, vertexBufferMemory);
    	}

    	void toVulkanObject()
    	{
			VkBuffer vertexBuffer;
			VkDeviceMemory vertexBufferMemory;
			createVertexBuffer(vertexBuffer, vertexBufferMemory); // The staging buffer should be created when instantiating the mesh

			// then in command buffer 
			vkCmdCopyBuffer(commandBuffer, srcBuffer, dstBuffer, 1, &copyRegion);

			

			

    		
			// return here

			// pipeline binding
			vkCmdBindPipeline(commandBuffers[i], VK_PIPELINE_BIND_POINT_GRAPHICS, graphicsPipeline);

			// vertex buffer binding 
			VkBuffer vertexBuffers[] = {vertexBuffer};
			VkDeviceSize offsets[] = {0};
			vkCmdBindVertexBuffers(commandBuffers[i], 0, 1, vertexBuffers, offsets);

			// draw command
			vkCmdDraw(commandBuffers[i], static_cast<uint32_t>(vertices.size()), 1, 0, 0); 		
    	}
    };
}

#endif //0