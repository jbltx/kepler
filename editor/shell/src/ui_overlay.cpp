#include "kepler/editor/ui_overlay.hpp"
#include "kepler/core/log.hpp"

#if defined(KEPLER_HAS_VULKAN)

#include "ui_overlay_vert_spv.hpp"
#include "ui_overlay_frag_spv.hpp"

#include <cstring>

namespace kepler::editor {

namespace {
constexpr VkFormat kUiFormat = VK_FORMAT_B8G8R8A8_UNORM;
}

UIOverlay::~UIOverlay() { shutdown(); }

bool UIOverlay::initialize(render::VulkanRHI& rhi) {
    rhi_ = &rhi;
    extent_ = rhi_->current_extent();
    if (extent_.width == 0 || extent_.height == 0) {
        Log::write(LogLevel::Error, "UIOverlay", "swapchain extent is 0");
        return false;
    }
    if (!create_texture(extent_))    return false;
    if (!create_staging(static_cast<VkDeviceSize>(extent_.width) * extent_.height * 4)) return false;
    if (!create_descriptor_set())    return false;
    if (!create_pipeline())          return false;
    Log::write(LogLevel::Info, "UIOverlay",
               "ready (" + std::to_string(extent_.width) + "x" +
               std::to_string(extent_.height) + ")");
    return true;
}

bool UIOverlay::resize() {
    if (!rhi_) return false;
    auto new_extent = rhi_->current_extent();
    if (new_extent.width == extent_.width && new_extent.height == extent_.height) {
        return true;
    }
    vkDeviceWaitIdle(rhi_->device());
    destroy_texture();
    destroy_staging();
    extent_ = new_extent;
    if (!create_texture(extent_)) return false;
    if (!create_staging(static_cast<VkDeviceSize>(extent_.width) * extent_.height * 4)) return false;
    // Rewrite the descriptor with the new image view + sampler.
    VkDescriptorImageInfo ii{};
    ii.sampler     = sampler_;
    ii.imageView   = image_view_;
    ii.imageLayout = VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL;
    VkWriteDescriptorSet w{VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET};
    w.dstSet = dset_;
    w.dstBinding = 0;
    w.descriptorCount = 1;
    w.descriptorType = VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER;
    w.pImageInfo = &ii;
    vkUpdateDescriptorSets(rhi_->device(), 1, &w, 0, nullptr);
    return true;
}

void UIOverlay::upload(const std::uint8_t* bgra, int width, int height, VkCommandBuffer cb) {
    if (!rhi_ || !bgra || cb == VK_NULL_HANDLE) return;
    if (width <= 0 || height <= 0) return;
    if (static_cast<uint32_t>(width)  != extent_.width ||
        static_cast<uint32_t>(height) != extent_.height) {
        // Lazy resize: CEF caught up to a window-size change with a paint at
        // a new dimension. Destroy the old texture + staging and reallocate
        // at the new extent, then continue with this upload. The OLD texture
        // kept rendering up to this point so the React UI never blinks out.
        vkDeviceWaitIdle(rhi_->device());
        destroy_texture();
        destroy_staging();
        extent_ = { static_cast<uint32_t>(width), static_cast<uint32_t>(height) };
        if (!create_texture(extent_)) return;
        if (!create_staging(static_cast<VkDeviceSize>(width) * height * 4)) return;
        VkDescriptorImageInfo ii{};
        ii.sampler     = sampler_;
        ii.imageView   = image_view_;
        ii.imageLayout = VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL;
        VkWriteDescriptorSet w{VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET};
        w.dstSet = dset_;
        w.dstBinding = 0;
        w.descriptorCount = 1;
        w.descriptorType = VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER;
        w.pImageInfo = &ii;
        vkUpdateDescriptorSets(rhi_->device(), 1, &w, 0, nullptr);
    }
    const VkDeviceSize byte_count = static_cast<VkDeviceSize>(width) * height * 4;
    if (byte_count > staging_size_) return;

    std::memcpy(staging_map_, bgra, byte_count);

    // Barrier: -> TRANSFER_DST_OPTIMAL.
    VkImageMemoryBarrier b1{VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER};
    b1.oldLayout = image_layout_;
    b1.newLayout = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
    b1.srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
    b1.dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
    b1.image = image_;
    b1.subresourceRange.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
    b1.subresourceRange.levelCount = 1;
    b1.subresourceRange.layerCount = 1;
    b1.srcAccessMask = (image_layout_ == VK_IMAGE_LAYOUT_UNDEFINED)
                       ? 0 : VK_ACCESS_SHADER_READ_BIT;
    b1.dstAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT;
    vkCmdPipelineBarrier(cb,
        VK_PIPELINE_STAGE_FRAGMENT_SHADER_BIT,
        VK_PIPELINE_STAGE_TRANSFER_BIT,
        0, 0, nullptr, 0, nullptr, 1, &b1);

    VkBufferImageCopy region{};
    region.imageSubresource.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
    region.imageSubresource.layerCount = 1;
    region.imageExtent = { extent_.width, extent_.height, 1 };
    vkCmdCopyBufferToImage(cb, staging_buf_, image_,
        VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &region);

    // Barrier: -> SHADER_READ_ONLY_OPTIMAL.
    VkImageMemoryBarrier b2 = b1;
    b2.oldLayout = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
    b2.newLayout = VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL;
    b2.srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT;
    b2.dstAccessMask = VK_ACCESS_SHADER_READ_BIT;
    vkCmdPipelineBarrier(cb,
        VK_PIPELINE_STAGE_TRANSFER_BIT,
        VK_PIPELINE_STAGE_FRAGMENT_SHADER_BIT,
        0, 0, nullptr, 0, nullptr, 1, &b2);

    image_layout_ = VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL;
}

void UIOverlay::draw(VkCommandBuffer cb, VkExtent2D extent) {
    if (!rhi_ || cb == VK_NULL_HANDLE || pipeline_ == VK_NULL_HANDLE) return;
    if (image_layout_ != VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL) return;

    VkViewport vp{};
    vp.x = 0; vp.y = 0;
    vp.width  = static_cast<float>(extent.width);
    vp.height = static_cast<float>(extent.height);
    vp.minDepth = 0; vp.maxDepth = 1;
    VkRect2D sc{ {0, 0}, extent };
    vkCmdSetViewport(cb, 0, 1, &vp);
    vkCmdSetScissor(cb, 0, 1, &sc);

    vkCmdBindPipeline(cb, VK_PIPELINE_BIND_POINT_GRAPHICS, pipeline_);
    vkCmdBindDescriptorSets(cb, VK_PIPELINE_BIND_POINT_GRAPHICS,
                            pipeline_layout_, 0, 1, &dset_, 0, nullptr);
    vkCmdDraw(cb, 3, 1, 0, 0);
}

void UIOverlay::shutdown() {
    if (!rhi_) return;
    VkDevice d = rhi_->device();
    if (d != VK_NULL_HANDLE) {
        vkDeviceWaitIdle(d);
        if (pipeline_       ) { vkDestroyPipeline(d, pipeline_, nullptr); pipeline_ = VK_NULL_HANDLE; }
        if (pipeline_layout_) { vkDestroyPipelineLayout(d, pipeline_layout_, nullptr); pipeline_layout_ = VK_NULL_HANDLE; }
        if (dset_pool_      ) { vkDestroyDescriptorPool(d, dset_pool_, nullptr); dset_pool_ = VK_NULL_HANDLE; dset_ = VK_NULL_HANDLE; }
        if (dset_layout_    ) { vkDestroyDescriptorSetLayout(d, dset_layout_, nullptr); dset_layout_ = VK_NULL_HANDLE; }
        destroy_staging();
        destroy_texture();
    }
    rhi_ = nullptr;
}

bool UIOverlay::create_texture(VkExtent2D extent) {
    VkDevice d = rhi_->device();
    VkImageCreateInfo ici{VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO};
    ici.imageType = VK_IMAGE_TYPE_2D;
    ici.format = kUiFormat;
    ici.extent = { extent.width, extent.height, 1 };
    ici.mipLevels = 1;
    ici.arrayLayers = 1;
    ici.samples = VK_SAMPLE_COUNT_1_BIT;
    ici.tiling = VK_IMAGE_TILING_OPTIMAL;
    ici.usage = VK_IMAGE_USAGE_TRANSFER_DST_BIT | VK_IMAGE_USAGE_SAMPLED_BIT;
    ici.sharingMode = VK_SHARING_MODE_EXCLUSIVE;
    ici.initialLayout = VK_IMAGE_LAYOUT_UNDEFINED;
    if (vkCreateImage(d, &ici, nullptr, &image_) != VK_SUCCESS) return false;

    VkMemoryRequirements mr;
    vkGetImageMemoryRequirements(d, image_, &mr);
    VkMemoryAllocateInfo mai{VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO};
    mai.allocationSize = mr.size;
    mai.memoryTypeIndex = find_memory_type(mr.memoryTypeBits, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT);
    if (vkAllocateMemory(d, &mai, nullptr, &image_mem_) != VK_SUCCESS) return false;
    vkBindImageMemory(d, image_, image_mem_, 0);

    VkImageViewCreateInfo vci{VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO};
    vci.image = image_;
    vci.viewType = VK_IMAGE_VIEW_TYPE_2D;
    vci.format = kUiFormat;
    vci.components.r = VK_COMPONENT_SWIZZLE_IDENTITY;
    vci.components.g = VK_COMPONENT_SWIZZLE_IDENTITY;
    vci.components.b = VK_COMPONENT_SWIZZLE_IDENTITY;
    vci.components.a = VK_COMPONENT_SWIZZLE_IDENTITY;
    vci.subresourceRange.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
    vci.subresourceRange.levelCount = 1;
    vci.subresourceRange.layerCount = 1;
    if (vkCreateImageView(d, &vci, nullptr, &image_view_) != VK_SUCCESS) return false;

    if (sampler_ == VK_NULL_HANDLE) {
        VkSamplerCreateInfo sci{VK_STRUCTURE_TYPE_SAMPLER_CREATE_INFO};
        sci.magFilter = VK_FILTER_LINEAR;
        sci.minFilter = VK_FILTER_LINEAR;
        sci.addressModeU = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE;
        sci.addressModeV = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE;
        sci.addressModeW = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE;
        sci.maxAnisotropy = 1.0f;
        if (vkCreateSampler(d, &sci, nullptr, &sampler_) != VK_SUCCESS) return false;
    }

    image_layout_ = VK_IMAGE_LAYOUT_UNDEFINED;
    return true;
}

void UIOverlay::destroy_texture() {
    VkDevice d = rhi_ ? rhi_->device() : VK_NULL_HANDLE;
    if (d == VK_NULL_HANDLE) return;
    if (image_view_) { vkDestroyImageView(d, image_view_, nullptr); image_view_ = VK_NULL_HANDLE; }
    if (image_     ) { vkDestroyImage(d, image_, nullptr);          image_      = VK_NULL_HANDLE; }
    if (image_mem_ ) { vkFreeMemory(d, image_mem_, nullptr);        image_mem_  = VK_NULL_HANDLE; }
    if (sampler_   ) { vkDestroySampler(d, sampler_, nullptr);      sampler_    = VK_NULL_HANDLE; }
    image_layout_ = VK_IMAGE_LAYOUT_UNDEFINED;
}

bool UIOverlay::create_staging(VkDeviceSize size) {
    VkDevice d = rhi_->device();
    VkBufferCreateInfo bci{VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO};
    bci.size = size;
    bci.usage = VK_BUFFER_USAGE_TRANSFER_SRC_BIT;
    bci.sharingMode = VK_SHARING_MODE_EXCLUSIVE;
    if (vkCreateBuffer(d, &bci, nullptr, &staging_buf_) != VK_SUCCESS) return false;

    VkMemoryRequirements mr;
    vkGetBufferMemoryRequirements(d, staging_buf_, &mr);
    VkMemoryAllocateInfo mai{VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO};
    mai.allocationSize = mr.size;
    mai.memoryTypeIndex = find_memory_type(mr.memoryTypeBits,
        VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT);
    if (vkAllocateMemory(d, &mai, nullptr, &staging_mem_) != VK_SUCCESS) return false;
    vkBindBufferMemory(d, staging_buf_, staging_mem_, 0);
    if (vkMapMemory(d, staging_mem_, 0, size, 0, &staging_map_) != VK_SUCCESS) return false;
    staging_size_ = size;
    return true;
}

void UIOverlay::destroy_staging() {
    VkDevice d = rhi_ ? rhi_->device() : VK_NULL_HANDLE;
    if (d == VK_NULL_HANDLE) return;
    if (staging_mem_ && staging_map_) { vkUnmapMemory(d, staging_mem_); staging_map_ = nullptr; }
    if (staging_buf_) { vkDestroyBuffer(d, staging_buf_, nullptr); staging_buf_ = VK_NULL_HANDLE; }
    if (staging_mem_) { vkFreeMemory(d, staging_mem_, nullptr);    staging_mem_ = VK_NULL_HANDLE; }
    staging_size_ = 0;
}

bool UIOverlay::create_descriptor_set() {
    VkDevice d = rhi_->device();

    VkDescriptorSetLayoutBinding lb{};
    lb.binding = 0;
    lb.descriptorType = VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER;
    lb.descriptorCount = 1;
    lb.stageFlags = VK_SHADER_STAGE_FRAGMENT_BIT;
    VkDescriptorSetLayoutCreateInfo lci{VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO};
    lci.bindingCount = 1;
    lci.pBindings = &lb;
    if (vkCreateDescriptorSetLayout(d, &lci, nullptr, &dset_layout_) != VK_SUCCESS) return false;

    VkDescriptorPoolSize ps{ VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER, 1 };
    VkDescriptorPoolCreateInfo pci{VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO};
    pci.maxSets = 1;
    pci.poolSizeCount = 1;
    pci.pPoolSizes = &ps;
    if (vkCreateDescriptorPool(d, &pci, nullptr, &dset_pool_) != VK_SUCCESS) return false;

    VkDescriptorSetAllocateInfo ai{VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO};
    ai.descriptorPool = dset_pool_;
    ai.descriptorSetCount = 1;
    ai.pSetLayouts = &dset_layout_;
    if (vkAllocateDescriptorSets(d, &ai, &dset_) != VK_SUCCESS) return false;

    VkDescriptorImageInfo ii{};
    ii.sampler     = sampler_;
    ii.imageView   = image_view_;
    ii.imageLayout = VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL;
    VkWriteDescriptorSet w{VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET};
    w.dstSet = dset_;
    w.dstBinding = 0;
    w.descriptorCount = 1;
    w.descriptorType = VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER;
    w.pImageInfo = &ii;
    vkUpdateDescriptorSets(d, 1, &w, 0, nullptr);
    return true;
}

bool UIOverlay::create_pipeline() {
    VkDevice d = rhi_->device();

    auto make_module = [d](const std::uint8_t* bytes, std::size_t size) {
        VkShaderModuleCreateInfo sci{VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO};
        sci.codeSize = size;
        sci.pCode = reinterpret_cast<const uint32_t*>(bytes);
        VkShaderModule m = VK_NULL_HANDLE;
        vkCreateShaderModule(d, &sci, nullptr, &m);
        return m;
    };
    VkShaderModule vs = make_module(kUiOverlayVertSpv, kUiOverlayVertSpvSize);
    VkShaderModule fs = make_module(kUiOverlayFragSpv, kUiOverlayFragSpvSize);
    if (!vs || !fs) {
        if (vs) vkDestroyShaderModule(d, vs, nullptr);
        if (fs) vkDestroyShaderModule(d, fs, nullptr);
        return false;
    }

    VkPipelineShaderStageCreateInfo stages[2]{};
    stages[0].sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO;
    stages[0].stage = VK_SHADER_STAGE_VERTEX_BIT;
    stages[0].module = vs;
    stages[0].pName = "main";
    stages[1].sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO;
    stages[1].stage = VK_SHADER_STAGE_FRAGMENT_BIT;
    stages[1].module = fs;
    stages[1].pName = "main";

    VkPipelineVertexInputStateCreateInfo vi{VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO};
    VkPipelineInputAssemblyStateCreateInfo ia{VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO};
    ia.topology = VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST;

    VkPipelineViewportStateCreateInfo vp{VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO};
    vp.viewportCount = 1;
    vp.scissorCount = 1;

    VkPipelineRasterizationStateCreateInfo rs{VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO};
    rs.polygonMode = VK_POLYGON_MODE_FILL;
    rs.cullMode = VK_CULL_MODE_NONE;
    rs.frontFace = VK_FRONT_FACE_COUNTER_CLOCKWISE;
    rs.lineWidth = 1.0f;

    VkPipelineMultisampleStateCreateInfo ms{VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO};
    ms.rasterizationSamples = VK_SAMPLE_COUNT_1_BIT;

    // Premultiplied-alpha blend over the existing scene.
    VkPipelineColorBlendAttachmentState ba{};
    ba.blendEnable = VK_TRUE;
    ba.srcColorBlendFactor = VK_BLEND_FACTOR_ONE;
    ba.dstColorBlendFactor = VK_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA;
    ba.colorBlendOp = VK_BLEND_OP_ADD;
    ba.srcAlphaBlendFactor = VK_BLEND_FACTOR_ONE;
    ba.dstAlphaBlendFactor = VK_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA;
    ba.alphaBlendOp = VK_BLEND_OP_ADD;
    ba.colorWriteMask = VK_COLOR_COMPONENT_R_BIT | VK_COLOR_COMPONENT_G_BIT |
                        VK_COLOR_COMPONENT_B_BIT | VK_COLOR_COMPONENT_A_BIT;
    VkPipelineColorBlendStateCreateInfo cb{VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO};
    cb.attachmentCount = 1;
    cb.pAttachments = &ba;

    VkDynamicState dyn_states[] = { VK_DYNAMIC_STATE_VIEWPORT, VK_DYNAMIC_STATE_SCISSOR };
    VkPipelineDynamicStateCreateInfo ds{VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO};
    ds.dynamicStateCount = 2;
    ds.pDynamicStates = dyn_states;

    VkPipelineLayoutCreateInfo plci{VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO};
    plci.setLayoutCount = 1;
    plci.pSetLayouts = &dset_layout_;
    if (vkCreatePipelineLayout(d, &plci, nullptr, &pipeline_layout_) != VK_SUCCESS) {
        vkDestroyShaderModule(d, vs, nullptr);
        vkDestroyShaderModule(d, fs, nullptr);
        return false;
    }

    VkGraphicsPipelineCreateInfo gpci{VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO};
    gpci.stageCount = 2;
    gpci.pStages = stages;
    gpci.pVertexInputState = &vi;
    gpci.pInputAssemblyState = &ia;
    gpci.pViewportState = &vp;
    gpci.pRasterizationState = &rs;
    gpci.pMultisampleState = &ms;
    gpci.pColorBlendState = &cb;
    gpci.pDynamicState = &ds;
    gpci.layout = pipeline_layout_;
    gpci.renderPass = rhi_->render_pass();
    gpci.subpass = 0;

    VkResult res = vkCreateGraphicsPipelines(d, VK_NULL_HANDLE, 1, &gpci, nullptr, &pipeline_);
    vkDestroyShaderModule(d, vs, nullptr);
    vkDestroyShaderModule(d, fs, nullptr);
    if (res != VK_SUCCESS) {
        Log::write(LogLevel::Error, "UIOverlay",
                   "vkCreateGraphicsPipelines failed: " + std::to_string(res));
        return false;
    }
    return true;
}

std::uint32_t UIOverlay::find_memory_type(std::uint32_t type_bits,
                                           VkMemoryPropertyFlags props) const {
    VkPhysicalDeviceMemoryProperties mp;
    vkGetPhysicalDeviceMemoryProperties(rhi_->physical_device(), &mp);
    for (std::uint32_t i = 0; i < mp.memoryTypeCount; ++i) {
        if ((type_bits & (1u << i)) &&
            (mp.memoryTypes[i].propertyFlags & props) == props) {
            return i;
        }
    }
    return 0;
}

} // namespace kepler::editor

#else  // KEPLER_HAS_VULKAN

namespace kepler::editor {
UIOverlay::~UIOverlay() = default;
bool UIOverlay::initialize(render::VulkanRHI&) { return false; }
bool UIOverlay::resize() { return false; }
void UIOverlay::upload(const std::uint8_t*, int, int, VkCommandBuffer) {}
void UIOverlay::draw(VkCommandBuffer, VkExtent2D) {}
void UIOverlay::shutdown() {}
} // namespace kepler::editor

#endif // KEPLER_HAS_VULKAN
