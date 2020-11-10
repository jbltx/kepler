#include "Triangle4RenderPipeline.h"

#include <KeplerEngine/Core/Time.h>

#include <fstream>
#include <array>

#define GLM_FORCE_RADIANS
#include <glm/glm.hpp>
#include <glm/gtc/matrix_transform.hpp>
#include <glm/vec2.hpp>
#include <glm/vec3.hpp>
#include <glm/mat4x4.hpp>

using namespace KeplerEngine;


struct Vertex
{
    glm::vec2 pos;
    glm::vec3 color;
};

const std::vector<Vertex> vertices = {
    {{-0.5f, -0.5f}, {1.0f, 0.0f, 0.0f}},
    {{0.5f, -0.5f}, {0.0f, 1.0f, 0.0f}},
    {{0.5f, 0.5f}, {0.0f, 0.0f, 1.0f}},
    {{-0.5f, 0.5f}, {1.0f, 1.0f, 1.0f}}
};

const std::vector<uint16_t> indices = {
    0, 1, 2, 2, 3, 0
};

struct UniformBufferObject {
    glm::mat4 model;
    glm::mat4 view;
    glm::mat4 proj;
};

static void createDescriptorSetLayout(RenderingContext* ctx, VkDescriptorSetLayout* descriptorSetLayout) {
    VkDescriptorSetLayoutBinding uboLayoutBinding{};
    uboLayoutBinding.binding = 0;
    uboLayoutBinding.descriptorCount = 1;
    uboLayoutBinding.descriptorType = VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER;
    uboLayoutBinding.pImmutableSamplers = nullptr;
    uboLayoutBinding.stageFlags = VK_SHADER_STAGE_VERTEX_BIT;

    VkDescriptorSetLayoutCreateInfo layoutInfo{};
    layoutInfo.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO;
    layoutInfo.bindingCount = 1;
    layoutInfo.pBindings = &uboLayoutBinding;

    if (ctx->devFuncs()->vkCreateDescriptorSetLayout(ctx->device(), &layoutInfo, nullptr, descriptorSetLayout) != VK_SUCCESS) {
        throw std::runtime_error("failed to create descriptor set layout!");
    }
}

static void createGraphicsPipeline(RenderingContext* ctx, VkPipelineLayout* layout, VkPipeline* pipeline, VkDescriptorSetLayout* descriptorSetLayout)
{
    const std::string vertShaderCode = "shaders/triangle4.vert.spv";
    const std::string fragShaderCode = "shaders/triangle4.frag.spv";

    VkShaderModule vertShaderModule = ctx->createShaderModule(vertShaderCode);
    VkShaderModule fragShaderModule = ctx->createShaderModule(fragShaderCode);

    VkPipelineShaderStageCreateInfo vertShaderStageInfo{};
    vertShaderStageInfo.sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO;
    vertShaderStageInfo.stage = VK_SHADER_STAGE_VERTEX_BIT;
    vertShaderStageInfo.module = vertShaderModule;
    vertShaderStageInfo.pName = "main";

    VkPipelineShaderStageCreateInfo fragShaderStageInfo{};
    fragShaderStageInfo.sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO;
    fragShaderStageInfo.stage = VK_SHADER_STAGE_FRAGMENT_BIT;
    fragShaderStageInfo.module = fragShaderModule;
    fragShaderStageInfo.pName = "main";

    VkPipelineShaderStageCreateInfo shaderStages[] = { vertShaderStageInfo, fragShaderStageInfo };

    VkPipelineVertexInputStateCreateInfo vertexInputInfo{};
    vertexInputInfo.sType = VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO;

    VkVertexInputBindingDescription bindingDescription{};
    bindingDescription.binding = 0;
    bindingDescription.stride = sizeof(Vertex);
    bindingDescription.inputRate = VK_VERTEX_INPUT_RATE_VERTEX;

    std::array<VkVertexInputAttributeDescription, 2> attributeDescriptions{};

    attributeDescriptions[0].binding = 0;
    attributeDescriptions[0].location = 0;
    attributeDescriptions[0].format = VK_FORMAT_R32G32_SFLOAT;
    attributeDescriptions[0].offset = offsetof(Vertex, pos);

    attributeDescriptions[1].binding = 0;
    attributeDescriptions[1].location = 1;
    attributeDescriptions[1].format = VK_FORMAT_R32G32B32_SFLOAT;
    attributeDescriptions[1].offset = offsetof(Vertex, color);

    vertexInputInfo.vertexBindingDescriptionCount = 1;
    vertexInputInfo.vertexAttributeDescriptionCount = static_cast<uint32_t>(attributeDescriptions.size());
    vertexInputInfo.pVertexBindingDescriptions = &bindingDescription;
    vertexInputInfo.pVertexAttributeDescriptions = attributeDescriptions.data();

    VkPipelineInputAssemblyStateCreateInfo inputAssembly{};
    inputAssembly.sType = VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO;
    inputAssembly.topology = VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST;
    inputAssembly.primitiveRestartEnable = VK_FALSE;

    VkViewport viewport{};
    viewport.x = 0.0f;
    viewport.y = 0.0f;
    viewport.width = (float)ctx->swapChainImageSize().width;
    viewport.height = (float)ctx->swapChainImageSize().height;
    viewport.minDepth = 0.0f;
    viewport.maxDepth = 1.0f;

    VkRect2D scissor{};
    scissor.offset = { 0, 0 };
    scissor.extent = ctx->swapChainImageSize();

    VkPipelineViewportStateCreateInfo viewportState{};
    viewportState.sType = VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO;
    viewportState.viewportCount = 1;
    viewportState.pViewports = &viewport;
    viewportState.scissorCount = 1;
    viewportState.pScissors = &scissor;

    VkPipelineRasterizationStateCreateInfo rasterizer{};
    rasterizer.sType = VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO;
    rasterizer.depthClampEnable = VK_FALSE;
    rasterizer.rasterizerDiscardEnable = VK_FALSE;
    rasterizer.polygonMode = VK_POLYGON_MODE_FILL;
    rasterizer.lineWidth = 1.0f;
    rasterizer.cullMode = VK_CULL_MODE_BACK_BIT;
    rasterizer.frontFace = VK_FRONT_FACE_COUNTER_CLOCKWISE;
    rasterizer.depthBiasEnable = VK_FALSE;

    VkPipelineMultisampleStateCreateInfo multisampling{};
    multisampling.sType = VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO;
    multisampling.sampleShadingEnable = VK_FALSE;
    multisampling.rasterizationSamples = VK_SAMPLE_COUNT_1_BIT;

    VkPipelineColorBlendAttachmentState colorBlendAttachment{};
    colorBlendAttachment.colorWriteMask = VK_COLOR_COMPONENT_R_BIT | VK_COLOR_COMPONENT_G_BIT | VK_COLOR_COMPONENT_B_BIT | VK_COLOR_COMPONENT_A_BIT;
    colorBlendAttachment.blendEnable = VK_FALSE;

    VkPipelineColorBlendStateCreateInfo colorBlending{};
    colorBlending.sType = VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO;
    colorBlending.logicOpEnable = VK_FALSE;
    colorBlending.logicOp = VK_LOGIC_OP_COPY;
    colorBlending.attachmentCount = 1;
    colorBlending.pAttachments = &colorBlendAttachment;
    colorBlending.blendConstants[0] = 0.0f;
    colorBlending.blendConstants[1] = 0.0f;
    colorBlending.blendConstants[2] = 0.0f;
    colorBlending.blendConstants[3] = 0.0f;

    VkPipelineDepthStencilStateCreateInfo depthStencilStateInfo = { VK_STRUCTURE_TYPE_PIPELINE_DEPTH_STENCIL_STATE_CREATE_INFO };
    depthStencilStateInfo.depthTestEnable = VK_TRUE;
    depthStencilStateInfo.depthWriteEnable = VK_TRUE;
    depthStencilStateInfo.depthCompareOp = VK_COMPARE_OP_LESS;
    depthStencilStateInfo.depthBoundsTestEnable = VK_FALSE;
    depthStencilStateInfo.stencilTestEnable = VK_FALSE;

    VkPipelineLayoutCreateInfo pipelineLayoutInfo{};
    pipelineLayoutInfo.sType = VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO;
    pipelineLayoutInfo.setLayoutCount = 1;
    pipelineLayoutInfo.pSetLayouts = descriptorSetLayout;
    pipelineLayoutInfo.pushConstantRangeCount = 0;

    if (ctx->devFuncs()->vkCreatePipelineLayout(ctx->device(), &pipelineLayoutInfo, nullptr, layout) != VK_SUCCESS) {
        throw std::runtime_error("failed to create pipeline layout!");
    }

    VkGraphicsPipelineCreateInfo pipelineInfo{};
    pipelineInfo.sType = VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO;
    pipelineInfo.stageCount = 2;
    pipelineInfo.pStages = shaderStages;
    pipelineInfo.pDepthStencilState = &depthStencilStateInfo;
    pipelineInfo.pVertexInputState = &vertexInputInfo;
    pipelineInfo.pInputAssemblyState = &inputAssembly;
    pipelineInfo.pViewportState = &viewportState;
    pipelineInfo.pRasterizationState = &rasterizer;
    pipelineInfo.pMultisampleState = &multisampling;
    pipelineInfo.pColorBlendState = &colorBlending;
    pipelineInfo.layout = *layout;
    pipelineInfo.renderPass = ctx->mainRenderPass();
    pipelineInfo.subpass = 0;
    pipelineInfo.basePipelineHandle = VK_NULL_HANDLE;

    if (ctx->devFuncs()->vkCreateGraphicsPipelines(ctx->device(), VK_NULL_HANDLE, 1, &pipelineInfo, nullptr, pipeline) != VK_SUCCESS) {
        throw std::runtime_error("failed to create graphics pipeline!");
    }

    ctx->devFuncs()->vkDestroyShaderModule(ctx->device(), fragShaderModule, nullptr);
    ctx->devFuncs()->vkDestroyShaderModule(ctx->device(), vertShaderModule, nullptr);
}

static void createDescriptorPool(RenderingContext* ctx, VkDescriptorPool* descriptorPool) {
    VkDescriptorPoolSize poolSize{};
    poolSize.type = VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER;
    poolSize.descriptorCount = static_cast<uint32_t>(ctx->swapChainImageCount());

    VkDescriptorPoolCreateInfo poolInfo{};
    poolInfo.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO;
    poolInfo.poolSizeCount = 1;
    poolInfo.pPoolSizes = &poolSize;
    poolInfo.maxSets = static_cast<uint32_t>(ctx->swapChainImageCount());

    if (ctx->devFuncs()->vkCreateDescriptorPool(ctx->device(), &poolInfo, nullptr, descriptorPool) != VK_SUCCESS) {
        throw std::runtime_error("failed to create descriptor pool!");
    }
}

static void createDescriptorSets(
    RenderingContext* ctx,
    std::vector<VkDescriptorSet>& descriptorSets,
    const VkDescriptorPool& descriptorPool,
    const VkDescriptorSetLayout& descriptorSetLayout,
    const std::vector<VkBuffer>& uniformBuffers)
{
    std::vector<VkDescriptorSetLayout> layouts(ctx->swapChainImageCount(), descriptorSetLayout);
    VkDescriptorSetAllocateInfo allocInfo{};
    allocInfo.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO;
    allocInfo.descriptorPool = descriptorPool;
    allocInfo.descriptorSetCount = static_cast<uint32_t>(ctx->swapChainImageCount());
    allocInfo.pSetLayouts = layouts.data();

    descriptorSets.resize(ctx->swapChainImageCount());
    if (ctx->devFuncs()->vkAllocateDescriptorSets(ctx->device(), &allocInfo, descriptorSets.data()) != VK_SUCCESS) {
        throw std::runtime_error("failed to allocate descriptor sets!");
    }

    for (size_t i = 0; i < ctx->swapChainImageCount(); i++) {
        VkDescriptorBufferInfo bufferInfo{};
        bufferInfo.buffer = uniformBuffers[i];
        bufferInfo.offset = 0;
        bufferInfo.range = sizeof(UniformBufferObject);

        VkWriteDescriptorSet descriptorWrite{};
        descriptorWrite.sType = VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET;
        descriptorWrite.dstSet = descriptorSets[i];
        descriptorWrite.dstBinding = 0;
        descriptorWrite.dstArrayElement = 0;
        descriptorWrite.descriptorType = VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER;
        descriptorWrite.descriptorCount = 1;
        descriptorWrite.pBufferInfo = &bufferInfo;

        ctx->devFuncs()->vkUpdateDescriptorSets(ctx->device(), 1, &descriptorWrite, 0, nullptr);
    }
}

void Triangle4RenderPipeline::preInitResources()
{

}

void Triangle4RenderPipeline::initResources()
{
    RenderingContext* ctx = renderingContext();

    ctx->createBuffer(
        sizeof(vertices[0]) * vertices.size(),
        vertices.data(),
        VK_BUFFER_USAGE_VERTEX_BUFFER_BIT,
        VMA_MEMORY_USAGE_GPU_ONLY, 
        &m_vertexBuffer, &m_vertexBufferAlloc);

    ctx->createBuffer(
        sizeof(indices[0]) * indices.size(),
        indices.data(),
        VK_BUFFER_USAGE_INDEX_BUFFER_BIT,
        VMA_MEMORY_USAGE_GPU_ONLY,
        &m_indexBuffer, &m_indexBufferAlloc);

    m_uniformBuffers.resize(ctx->swapChainImageCount());
    m_uniformBuffersAlloc.resize(ctx->swapChainImageCount());

    for (size_t i = 0; i < ctx->swapChainImageCount(); i++) {
        ctx->createBuffer(
            sizeof(UniformBufferObject),
            nullptr,
            VK_BUFFER_USAGE_UNIFORM_BUFFER_BIT, 
            VMA_MEMORY_USAGE_CPU_TO_GPU,
            &m_uniformBuffers[i], &m_uniformBuffersAlloc[i]);
    }
}

void Triangle4RenderPipeline::initSwapChainResources()
{
    RenderingContext* ctx = renderingContext();
    createDescriptorSetLayout(ctx, &m_descriptorSetLayout);
    createGraphicsPipeline(ctx, &m_layout, &m_pipeline, &m_descriptorSetLayout);

    createDescriptorPool(ctx, &m_descriptorPool);
    createDescriptorSets(ctx, m_descriptorSets, m_descriptorPool, m_descriptorSetLayout, m_uniformBuffers);
}

void Triangle4RenderPipeline::render(const std::vector<CameraComponent*> &cameras)
{
    RenderingContext* ctx = renderingContext();
    VkCommandBuffer cmdBuf = ctx->currentMainCommandBuffer();
    int currentImage = ctx->currentImage();

    // update ubo
    {
        UniformBufferObject ubo{};
        ubo.model = glm::rotate(glm::mat4(1.0f), Time::time() * glm::radians(90.0f), glm::vec3(0.0f, 0.0f, 1.0f));
        ubo.view = glm::lookAt(glm::vec3(2.0f, 2.0f, 2.0f), glm::vec3(0.0f, 0.0f, 0.0f), glm::vec3(0.0f, 0.0f, 1.0f));
        ubo.proj = glm::perspective(glm::radians(45.0f), (float)ctx->swapChainImageSize().width / (float)ctx->swapChainImageSize().height, 0.1f, 10.0f);
        ubo.proj[1][1] *= -1;

        void* uboData;
        VkResult err = vmaMapMemory(ctx->allocator(), m_uniformBuffersAlloc[currentImage], &uboData);
        if (err != VK_SUCCESS) throw std::runtime_error("map failed");
        {
            memcpy(uboData, &ubo, sizeof(ubo));
        }
        vmaUnmapMemory(ctx->allocator(), m_uniformBuffersAlloc[currentImage]);
    }

    VkRenderPassBeginInfo renderPassInfo{};
    renderPassInfo.sType = VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO;
    renderPassInfo.renderPass = ctx->mainRenderPass();
    renderPassInfo.framebuffer = ctx->currentFrameBuffer();
    renderPassInfo.renderArea.offset = { 0, 0 };
    renderPassInfo.renderArea.extent = ctx->swapChainImageSize();

    VkClearValue clearValues[2];
    memset(clearValues, 0, sizeof(clearValues));
    clearValues[0].color.float32[0] = 0.25f;
    clearValues[0].color.float32[1] = 0.25f;
    clearValues[0].color.float32[2] = 0.5f;
    clearValues[0].color.float32[3] = 1.0f;
    clearValues[1].depthStencil.depth = 1.0f;

    renderPassInfo.clearValueCount = (uint32_t)_countof(clearValues);
    renderPassInfo.pClearValues = clearValues;

    ctx->devFuncs()->vkCmdBeginRenderPass(cmdBuf, &renderPassInfo, VK_SUBPASS_CONTENTS_INLINE);

        ctx->devFuncs()->vkCmdBindPipeline(cmdBuf, VK_PIPELINE_BIND_POINT_GRAPHICS, m_pipeline);

        VkBuffer vertexBuffers[] = { m_vertexBuffer };
        VkDeviceSize offsets[] = { 0 };
        ctx->devFuncs()->vkCmdBindVertexBuffers(cmdBuf, 0, 1, vertexBuffers, offsets);

        ctx->devFuncs()->vkCmdBindIndexBuffer(cmdBuf, m_indexBuffer, 0, VK_INDEX_TYPE_UINT16);

        ctx->devFuncs()->vkCmdBindDescriptorSets(cmdBuf, 
            VK_PIPELINE_BIND_POINT_GRAPHICS, m_layout, 0, 1, &m_descriptorSets[currentImage], 0, nullptr);

        ctx->devFuncs()->vkCmdDrawIndexed(cmdBuf, static_cast<uint32_t>(indices.size()), 1, 0, 0, 0);

    ctx->devFuncs()->vkCmdEndRenderPass(cmdBuf);
}

void Triangle4RenderPipeline::releaseSwapChainResources()
{
    RenderingContext* ctx = renderingContext();

    ctx->devFuncs()->vkDestroyPipeline(ctx->device(), m_pipeline, nullptr);
    ctx->devFuncs()->vkDestroyPipelineLayout(ctx->device(), m_layout, nullptr);
    ctx->devFuncs()->vkDestroyDescriptorSetLayout(ctx->device(), m_descriptorSetLayout, nullptr);
    ctx->devFuncs()->vkDestroyDescriptorPool(ctx->device(), m_descriptorPool, nullptr);
}

void Triangle4RenderPipeline::releaseResources()
{
    RenderingContext* ctx = renderingContext();

    vmaDestroyBuffer(ctx->allocator(), m_indexBuffer, m_indexBufferAlloc);

    vmaDestroyBuffer(ctx->allocator(), m_vertexBuffer, m_vertexBufferAlloc);

    for (size_t i = 0; i < ctx->swapChainImageCount(); i++) 
    {
        vmaDestroyBuffer(ctx->allocator(), m_uniformBuffers[i], m_uniformBuffersAlloc[i]);
    }
}