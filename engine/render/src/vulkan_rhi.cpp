#include "kepler/render/vulkan_rhi.hpp"
#include "kepler/core/log.hpp"

#include <algorithm>
#include <array>
#include <cstring>
#include <vector>

namespace kepler::render {

#if defined(KEPLER_HAS_VULKAN)

namespace {

constexpr u32 kFramesInFlight = 2;

#define VK_CHECK(expr)                                                                 \
    do {                                                                               \
        VkResult _res = (expr);                                                        \
        if (_res != VK_SUCCESS) {                                                      \
            Log::write(LogLevel::Error, "VulkanRHI",                                   \
                       std::string(#expr) + " failed: " + std::to_string(_res));       \
            return false;                                                              \
        }                                                                              \
    } while (0)

const char* device_type_name(VkPhysicalDeviceType t) {
    switch (t) {
        case VK_PHYSICAL_DEVICE_TYPE_INTEGRATED_GPU: return "integrated";
        case VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU:   return "discrete";
        case VK_PHYSICAL_DEVICE_TYPE_VIRTUAL_GPU:    return "virtual";
        case VK_PHYSICAL_DEVICE_TYPE_CPU:            return "cpu";
        default:                                     return "other";
    }
}

} // namespace

struct VulkanRHI::Impl {
    VkInstance       instance        = VK_NULL_HANDLE;
    VkPhysicalDevice physical_device = VK_NULL_HANDLE;
    VkDevice         device          = VK_NULL_HANDLE;
    u32              graphics_family = 0;
    VkQueue          graphics_queue  = VK_NULL_HANDLE;

    VkSurfaceKHR     surface         = VK_NULL_HANDLE;
    VkSwapchainKHR   swapchain       = VK_NULL_HANDLE;
    VkFormat         swapchain_format = VK_FORMAT_UNDEFINED;
    VkExtent2D       swapchain_extent{};
    std::vector<VkImage>       swapchain_images;
    std::vector<VkImageView>   swapchain_image_views;
    std::vector<VkFramebuffer> framebuffers;
    VkRenderPass     render_pass     = VK_NULL_HANDLE;

    VkCommandPool    command_pool    = VK_NULL_HANDLE;
    std::array<VkCommandBuffer, kFramesInFlight> command_buffers{};
    std::array<VkSemaphore,    kFramesInFlight> image_available{};
    std::array<VkSemaphore,    kFramesInFlight> render_finished{};
    std::array<VkFence,        kFramesInFlight> in_flight{};

    // Pipelines registered via create_pipeline. Index 0 is reserved as
    // kInvalidPipelineHandle; real pipelines start at 1.
    struct PipelineSlot {
        VkPipeline       pipeline = VK_NULL_HANDLE;
        VkPipelineLayout layout   = VK_NULL_HANDLE;
        bool             alive    = false;
    };
    std::vector<PipelineSlot> pipelines{ PipelineSlot{} };

    u32 current_frame = 0;
    u32 current_image = 0;
    bool frame_in_progress = false;

    std::optional<VulkanRHI::ViewportRect> viewport_override;

    std::string device_name_str;
    int target_width = 0;
    int target_height = 0;
};

VulkanRHI::VulkanRHI() = default;
VulkanRHI::~VulkanRHI() {
    if (initialized_) shutdown();
}

bool VulkanRHI::initialize(const RHIConfig& config) {
    if (initialized_) return false;
    config_ = config;
    initialized_ = true;
    Log::write(LogLevel::Info, "VulkanRHI",
               "minimal init (no surface) — call initialize_vulkan() to bring up the device");
    return true;
}

bool VulkanRHI::initialize_vulkan(const VulkanInitParams& params) {
    if (impl_) {
        Log::write(LogLevel::Warn, "VulkanRHI", "already initialized");
        return false;
    }
    impl_ = std::make_unique<Impl>();
    impl_->target_width = params.width;
    impl_->target_height = params.height;
    config_.width = static_cast<u32>(params.width);
    config_.height = static_cast<u32>(params.height);
    config_.validation_layers = params.validation_layers;

    if (params.get_loader) {
        auto gpa = reinterpret_cast<PFN_vkGetInstanceProcAddr>(params.get_loader());
        if (!gpa) {
            Log::write(LogLevel::Error, "VulkanRHI", "loader callback returned null");
            return false;
        }
        volkInitializeCustom(gpa);
    } else {
        VK_CHECK(volkInitialize());
    }

    VkApplicationInfo app_info{VK_STRUCTURE_TYPE_APPLICATION_INFO};
    app_info.pApplicationName = "Kepler";
    app_info.applicationVersion = VK_MAKE_VERSION(0, 1, 0);
    app_info.pEngineName = "Kepler";
    app_info.engineVersion = VK_MAKE_VERSION(0, 1, 0);
    app_info.apiVersion = VK_API_VERSION_1_2;

    // Enumerate what the driver actually supports so we don't request a
    // missing extension and trip VK_ERROR_EXTENSION_NOT_PRESENT.
    u32 avail_count = 0;
    vkEnumerateInstanceExtensionProperties(nullptr, &avail_count, nullptr);
    std::vector<VkExtensionProperties> avail_ext(avail_count);
    vkEnumerateInstanceExtensionProperties(nullptr, &avail_count, avail_ext.data());
    auto has_ext = [&](const char* name) {
        for (auto& e : avail_ext) {
            if (std::strcmp(e.extensionName, name) == 0) return true;
        }
        return false;
    };

    std::vector<const char*> extensions = params.required_extensions;
    bool portability_enum = false;
    if (has_ext(VK_KHR_PORTABILITY_ENUMERATION_EXTENSION_NAME)) {
        extensions.push_back(VK_KHR_PORTABILITY_ENUMERATION_EXTENSION_NAME);
        portability_enum = true;
    }
    // Dedupe (SDL3 may already include some of what we add).
    std::sort(extensions.begin(), extensions.end(),
              [](const char* a, const char* b) { return std::strcmp(a, b) < 0; });
    extensions.erase(std::unique(extensions.begin(), extensions.end(),
                                 [](const char* a, const char* b) {
                                     return std::strcmp(a, b) == 0;
                                 }),
                     extensions.end());

    // Drop anything the driver doesn't actually expose; log so we can debug.
    for (auto it = extensions.begin(); it != extensions.end();) {
        if (!has_ext(*it)) {
            Log::write(LogLevel::Warn, "VulkanRHI",
                       std::string("dropping unsupported instance extension: ") + *it);
            it = extensions.erase(it);
        } else {
            ++it;
        }
    }

    VkInstanceCreateInfo ici{VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO};
    ici.pApplicationInfo = &app_info;
    ici.flags = portability_enum ? VK_INSTANCE_CREATE_ENUMERATE_PORTABILITY_BIT_KHR : 0;
    ici.enabledExtensionCount = static_cast<u32>(extensions.size());
    ici.ppEnabledExtensionNames = extensions.data();
    VK_CHECK(vkCreateInstance(&ici, nullptr, &impl_->instance));
    volkLoadInstance(impl_->instance);

    if (!params.create_surface) {
        Log::write(LogLevel::Error, "VulkanRHI", "no surface creator supplied");
        return false;
    }
    impl_->surface = params.create_surface(impl_->instance);
    if (impl_->surface == VK_NULL_HANDLE) {
        Log::write(LogLevel::Error, "VulkanRHI", "surface creation returned null");
        return false;
    }

    u32 dev_count = 0;
    vkEnumeratePhysicalDevices(impl_->instance, &dev_count, nullptr);
    if (dev_count == 0) {
        Log::write(LogLevel::Error, "VulkanRHI", "no Vulkan physical devices found");
        return false;
    }
    std::vector<VkPhysicalDevice> devs(dev_count);
    vkEnumeratePhysicalDevices(impl_->instance, &dev_count, devs.data());
    for (auto pd : devs) {
        u32 qf_count = 0;
        vkGetPhysicalDeviceQueueFamilyProperties(pd, &qf_count, nullptr);
        std::vector<VkQueueFamilyProperties> qfs(qf_count);
        vkGetPhysicalDeviceQueueFamilyProperties(pd, &qf_count, qfs.data());
        for (u32 i = 0; i < qf_count; ++i) {
            if (!(qfs[i].queueFlags & VK_QUEUE_GRAPHICS_BIT)) continue;
            VkBool32 supported = VK_FALSE;
            vkGetPhysicalDeviceSurfaceSupportKHR(pd, i, impl_->surface, &supported);
            if (supported) {
                impl_->physical_device = pd;
                impl_->graphics_family = i;
                break;
            }
        }
        if (impl_->physical_device != VK_NULL_HANDLE) break;
    }
    if (impl_->physical_device == VK_NULL_HANDLE) {
        Log::write(LogLevel::Error, "VulkanRHI", "no graphics+present queue family");
        return false;
    }
    VkPhysicalDeviceProperties props{};
    vkGetPhysicalDeviceProperties(impl_->physical_device, &props);
    impl_->device_name_str = props.deviceName;
    Log::write(LogLevel::Info, "VulkanRHI",
               "device: " + impl_->device_name_str + " (" +
               device_type_name(props.deviceType) + ")");

    float prio = 1.0f;
    VkDeviceQueueCreateInfo qci{VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO};
    qci.queueFamilyIndex = impl_->graphics_family;
    qci.queueCount = 1;
    qci.pQueuePriorities = &prio;

    std::vector<const char*> dev_extensions = {
        VK_KHR_SWAPCHAIN_EXTENSION_NAME,
        "VK_KHR_portability_subset",
    };

    VkDeviceCreateInfo dci{VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO};
    dci.queueCreateInfoCount = 1;
    dci.pQueueCreateInfos = &qci;
    dci.enabledExtensionCount = static_cast<u32>(dev_extensions.size());
    dci.ppEnabledExtensionNames = dev_extensions.data();
    VK_CHECK(vkCreateDevice(impl_->physical_device, &dci, nullptr, &impl_->device));
    volkLoadDevice(impl_->device);
    vkGetDeviceQueue(impl_->device, impl_->graphics_family, 0, &impl_->graphics_queue);

    if (!create_swapchain()) return false;
    if (!create_render_pass_and_framebuffers()) return false;

    VkCommandPoolCreateInfo pool_ci{VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO};
    pool_ci.flags = VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT;
    pool_ci.queueFamilyIndex = impl_->graphics_family;
    VK_CHECK(vkCreateCommandPool(impl_->device, &pool_ci, nullptr, &impl_->command_pool));

    VkCommandBufferAllocateInfo cba{VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO};
    cba.commandPool = impl_->command_pool;
    cba.level = VK_COMMAND_BUFFER_LEVEL_PRIMARY;
    cba.commandBufferCount = kFramesInFlight;
    VK_CHECK(vkAllocateCommandBuffers(impl_->device, &cba, impl_->command_buffers.data()));

    VkSemaphoreCreateInfo sci{VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO};
    VkFenceCreateInfo fci{VK_STRUCTURE_TYPE_FENCE_CREATE_INFO};
    fci.flags = VK_FENCE_CREATE_SIGNALED_BIT;
    for (u32 i = 0; i < kFramesInFlight; ++i) {
        VK_CHECK(vkCreateSemaphore(impl_->device, &sci, nullptr, &impl_->image_available[i]));
        VK_CHECK(vkCreateSemaphore(impl_->device, &sci, nullptr, &impl_->render_finished[i]));
        VK_CHECK(vkCreateFence(impl_->device,     &fci, nullptr, &impl_->in_flight[i]));
    }

    initialized_ = true;
    Log::write(LogLevel::Info, "VulkanRHI",
               "initialized (" + std::to_string(impl_->swapchain_extent.width) + "x" +
               std::to_string(impl_->swapchain_extent.height) + ")");
    return true;
}

bool VulkanRHI::create_swapchain() {
    auto& I = *impl_;

    VkSurfaceCapabilitiesKHR caps{};
    vkGetPhysicalDeviceSurfaceCapabilitiesKHR(I.physical_device, I.surface, &caps);

    u32 fmt_count = 0;
    vkGetPhysicalDeviceSurfaceFormatsKHR(I.physical_device, I.surface, &fmt_count, nullptr);
    std::vector<VkSurfaceFormatKHR> formats(fmt_count);
    vkGetPhysicalDeviceSurfaceFormatsKHR(I.physical_device, I.surface, &fmt_count, formats.data());
    VkSurfaceFormatKHR chosen = formats[0];
    for (auto& f : formats) {
        if (f.format == VK_FORMAT_B8G8R8A8_UNORM &&
            f.colorSpace == VK_COLOR_SPACE_SRGB_NONLINEAR_KHR) {
            chosen = f;
            break;
        }
    }
    I.swapchain_format = chosen.format;

    VkExtent2D extent = caps.currentExtent;
    if (extent.width == UINT32_MAX) {
        extent.width  = std::clamp(static_cast<u32>(I.target_width),
                                    caps.minImageExtent.width,  caps.maxImageExtent.width);
        extent.height = std::clamp(static_cast<u32>(I.target_height),
                                    caps.minImageExtent.height, caps.maxImageExtent.height);
    }
    I.swapchain_extent = extent;

    u32 image_count = caps.minImageCount + 1;
    if (caps.maxImageCount > 0) image_count = std::min(image_count, caps.maxImageCount);

    VkSwapchainCreateInfoKHR sci{VK_STRUCTURE_TYPE_SWAPCHAIN_CREATE_INFO_KHR};
    sci.surface = I.surface;
    sci.minImageCount = image_count;
    sci.imageFormat = chosen.format;
    sci.imageColorSpace = chosen.colorSpace;
    sci.imageExtent = extent;
    sci.imageArrayLayers = 1;
    sci.imageUsage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT;
    sci.imageSharingMode = VK_SHARING_MODE_EXCLUSIVE;
    sci.preTransform = caps.currentTransform;
    sci.compositeAlpha = VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR;
    sci.presentMode = VK_PRESENT_MODE_FIFO_KHR;
    sci.clipped = VK_TRUE;
    sci.oldSwapchain = VK_NULL_HANDLE;
    VK_CHECK(vkCreateSwapchainKHR(I.device, &sci, nullptr, &I.swapchain));

    u32 ic = 0;
    vkGetSwapchainImagesKHR(I.device, I.swapchain, &ic, nullptr);
    I.swapchain_images.resize(ic);
    vkGetSwapchainImagesKHR(I.device, I.swapchain, &ic, I.swapchain_images.data());

    I.swapchain_image_views.resize(ic);
    for (u32 i = 0; i < ic; ++i) {
        VkImageViewCreateInfo ivci{VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO};
        ivci.image = I.swapchain_images[i];
        ivci.viewType = VK_IMAGE_VIEW_TYPE_2D;
        ivci.format = I.swapchain_format;
        ivci.components = {VK_COMPONENT_SWIZZLE_IDENTITY, VK_COMPONENT_SWIZZLE_IDENTITY,
                           VK_COMPONENT_SWIZZLE_IDENTITY, VK_COMPONENT_SWIZZLE_IDENTITY};
        ivci.subresourceRange = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1};
        VK_CHECK(vkCreateImageView(I.device, &ivci, nullptr, &I.swapchain_image_views[i]));
    }
    return true;
}

void VulkanRHI::destroy_swapchain() {
    auto& I = *impl_;
    for (auto v : I.swapchain_image_views) vkDestroyImageView(I.device, v, nullptr);
    I.swapchain_image_views.clear();
    if (I.swapchain) {
        vkDestroySwapchainKHR(I.device, I.swapchain, nullptr);
        I.swapchain = VK_NULL_HANDLE;
    }
    I.swapchain_images.clear();
}

bool VulkanRHI::create_render_pass_and_framebuffers() {
    auto& I = *impl_;

    VkAttachmentDescription color{};
    color.format = I.swapchain_format;
    color.samples = VK_SAMPLE_COUNT_1_BIT;
    color.loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR;
    color.storeOp = VK_ATTACHMENT_STORE_OP_STORE;
    color.stencilLoadOp = VK_ATTACHMENT_LOAD_OP_DONT_CARE;
    color.stencilStoreOp = VK_ATTACHMENT_STORE_OP_DONT_CARE;
    color.initialLayout = VK_IMAGE_LAYOUT_UNDEFINED;
    color.finalLayout = VK_IMAGE_LAYOUT_PRESENT_SRC_KHR;

    VkAttachmentReference color_ref{0, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL};

    VkSubpassDescription sub{};
    sub.pipelineBindPoint = VK_PIPELINE_BIND_POINT_GRAPHICS;
    sub.colorAttachmentCount = 1;
    sub.pColorAttachments = &color_ref;

    VkSubpassDependency dep{};
    dep.srcSubpass = VK_SUBPASS_EXTERNAL;
    dep.dstSubpass = 0;
    dep.srcStageMask = VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT;
    dep.srcAccessMask = 0;
    dep.dstStageMask = VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT;
    dep.dstAccessMask = VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT;

    VkRenderPassCreateInfo rpci{VK_STRUCTURE_TYPE_RENDER_PASS_CREATE_INFO};
    rpci.attachmentCount = 1;
    rpci.pAttachments = &color;
    rpci.subpassCount = 1;
    rpci.pSubpasses = &sub;
    rpci.dependencyCount = 1;
    rpci.pDependencies = &dep;
    VK_CHECK(vkCreateRenderPass(I.device, &rpci, nullptr, &I.render_pass));

    I.framebuffers.resize(I.swapchain_image_views.size());
    for (size_t i = 0; i < I.swapchain_image_views.size(); ++i) {
        VkFramebufferCreateInfo fci{VK_STRUCTURE_TYPE_FRAMEBUFFER_CREATE_INFO};
        fci.renderPass = I.render_pass;
        fci.attachmentCount = 1;
        fci.pAttachments = &I.swapchain_image_views[i];
        fci.width = I.swapchain_extent.width;
        fci.height = I.swapchain_extent.height;
        fci.layers = 1;
        VK_CHECK(vkCreateFramebuffer(I.device, &fci, nullptr, &I.framebuffers[i]));
    }
    return true;
}

void VulkanRHI::destroy_render_pass_and_framebuffers() {
    auto& I = *impl_;
    for (auto fb : I.framebuffers) vkDestroyFramebuffer(I.device, fb, nullptr);
    I.framebuffers.clear();
    if (I.render_pass) {
        vkDestroyRenderPass(I.device, I.render_pass, nullptr);
        I.render_pass = VK_NULL_HANDLE;
    }
}

PipelineHandle VulkanRHI::create_pipeline(const PipelineDesc& desc) {
    if (!impl_ || !impl_->device) return kInvalidPipelineHandle;
    auto& I = *impl_;

    // Build a VkShaderModule per ShaderModule in the desc and remember the
    // matching VkPipelineShaderStageCreateInfo (with entry-point string kept
    // alive on the stack until vkCreateGraphicsPipelines returns).
    std::vector<VkShaderModule> modules;
    std::vector<VkPipelineShaderStageCreateInfo> stages;
    modules.reserve(desc.shaders.size());
    stages.reserve(desc.shaders.size());

    auto stage_to_vk = [](ShaderStage s) -> VkShaderStageFlagBits {
        switch (s) {
            case ShaderStage::Vertex:      return VK_SHADER_STAGE_VERTEX_BIT;
            case ShaderStage::Fragment:    return VK_SHADER_STAGE_FRAGMENT_BIT;
            case ShaderStage::Compute:     return VK_SHADER_STAGE_COMPUTE_BIT;
            case ShaderStage::Geometry:    return VK_SHADER_STAGE_GEOMETRY_BIT;
            case ShaderStage::TessControl: return VK_SHADER_STAGE_TESSELLATION_CONTROL_BIT;
            case ShaderStage::TessEval:    return VK_SHADER_STAGE_TESSELLATION_EVALUATION_BIT;
        }
        return VK_SHADER_STAGE_VERTEX_BIT;
    };

    for (const auto& sm : desc.shaders) {
        VkShaderModuleCreateInfo smci{VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO};
        smci.codeSize = sm.bytecode.size();
        smci.pCode = reinterpret_cast<const uint32_t*>(sm.bytecode.data());
        VkShaderModule mod = VK_NULL_HANDLE;
        if (vkCreateShaderModule(I.device, &smci, nullptr, &mod) != VK_SUCCESS) {
            for (auto m : modules) vkDestroyShaderModule(I.device, m, nullptr);
            Log::write(LogLevel::Error, "VulkanRHI",
                       "create_pipeline: vkCreateShaderModule failed for " + sm.name);
            return kInvalidPipelineHandle;
        }
        modules.push_back(mod);

        VkPipelineShaderStageCreateInfo psci{VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO};
        psci.stage  = stage_to_vk(sm.stage);
        psci.module = mod;
        psci.pName  = sm.entry_point.c_str();  // valid for the duration of this call
        stages.push_back(psci);
    }

    VkPipelineVertexInputStateCreateInfo vi{VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO};
    // For now: no vertex buffers (vertices baked into shaders or pulled from
    // an SSBO bound separately later).

    VkPipelineInputAssemblyStateCreateInfo ia{VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO};
    auto topology_to_vk = [](PrimitiveTopology t) {
        switch (t) {
            case PrimitiveTopology::TriangleList:  return VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST;
            case PrimitiveTopology::TriangleStrip: return VK_PRIMITIVE_TOPOLOGY_TRIANGLE_STRIP;
            case PrimitiveTopology::LineList:      return VK_PRIMITIVE_TOPOLOGY_LINE_LIST;
            case PrimitiveTopology::LineStrip:     return VK_PRIMITIVE_TOPOLOGY_LINE_STRIP;
            case PrimitiveTopology::PointList:     return VK_PRIMITIVE_TOPOLOGY_POINT_LIST;
        }
        return VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST;
    };
    ia.topology = topology_to_vk(desc.rasterization.topology);

    VkPipelineViewportStateCreateInfo vp{VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO};
    vp.viewportCount = 1;
    vp.scissorCount  = 1;

    VkPipelineRasterizationStateCreateInfo rs{VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO};
    rs.polygonMode = desc.rasterization.wireframe ? VK_POLYGON_MODE_LINE : VK_POLYGON_MODE_FILL;
    auto cull_to_vk = [](CullMode c) -> VkCullModeFlags {
        switch (c) {
            case CullMode::None:  return VK_CULL_MODE_NONE;
            case CullMode::Front: return VK_CULL_MODE_FRONT_BIT;
            case CullMode::Back:  return VK_CULL_MODE_BACK_BIT;
        }
        return VK_CULL_MODE_NONE;
    };
    rs.cullMode  = cull_to_vk(desc.rasterization.cull_mode);
    rs.frontFace = desc.rasterization.front_face == FrontFace::Clockwise
                       ? VK_FRONT_FACE_CLOCKWISE
                       : VK_FRONT_FACE_COUNTER_CLOCKWISE;
    rs.lineWidth = 1.0f;

    VkPipelineMultisampleStateCreateInfo ms{VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO};
    ms.rasterizationSamples = VK_SAMPLE_COUNT_1_BIT;

    auto blend_factor_to_vk = [](BlendFactor f) -> VkBlendFactor {
        switch (f) {
            case BlendFactor::Zero:             return VK_BLEND_FACTOR_ZERO;
            case BlendFactor::One:              return VK_BLEND_FACTOR_ONE;
            case BlendFactor::SrcAlpha:         return VK_BLEND_FACTOR_SRC_ALPHA;
            case BlendFactor::OneMinusSrcAlpha: return VK_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA;
            case BlendFactor::DstAlpha:         return VK_BLEND_FACTOR_DST_ALPHA;
            case BlendFactor::OneMinusDstAlpha: return VK_BLEND_FACTOR_ONE_MINUS_DST_ALPHA;
        }
        return VK_BLEND_FACTOR_ZERO;
    };
    auto blend_op_to_vk = [](BlendOp o) -> VkBlendOp {
        switch (o) {
            case BlendOp::Add:             return VK_BLEND_OP_ADD;
            case BlendOp::Subtract:        return VK_BLEND_OP_SUBTRACT;
            case BlendOp::ReverseSubtract: return VK_BLEND_OP_REVERSE_SUBTRACT;
            case BlendOp::Min:             return VK_BLEND_OP_MIN;
            case BlendOp::Max:             return VK_BLEND_OP_MAX;
        }
        return VK_BLEND_OP_ADD;
    };

    VkPipelineColorBlendAttachmentState ba{};
    ba.colorWriteMask = VK_COLOR_COMPONENT_R_BIT | VK_COLOR_COMPONENT_G_BIT |
                        VK_COLOR_COMPONENT_B_BIT | VK_COLOR_COMPONENT_A_BIT;
    ba.blendEnable = desc.blend.enabled ? VK_TRUE : VK_FALSE;
    ba.srcColorBlendFactor = blend_factor_to_vk(desc.blend.src_color);
    ba.dstColorBlendFactor = blend_factor_to_vk(desc.blend.dst_color);
    ba.colorBlendOp        = blend_op_to_vk(desc.blend.color_op);
    ba.srcAlphaBlendFactor = blend_factor_to_vk(desc.blend.src_alpha);
    ba.dstAlphaBlendFactor = blend_factor_to_vk(desc.blend.dst_alpha);
    ba.alphaBlendOp        = blend_op_to_vk(desc.blend.alpha_op);

    VkPipelineColorBlendStateCreateInfo cb{VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO};
    cb.attachmentCount = 1;
    cb.pAttachments = &ba;

    VkDynamicState dyn_states[] = { VK_DYNAMIC_STATE_VIEWPORT, VK_DYNAMIC_STATE_SCISSOR };
    VkPipelineDynamicStateCreateInfo ds{VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO};
    ds.dynamicStateCount = 2;
    ds.pDynamicStates = dyn_states;

    VkPipelineLayout layout = VK_NULL_HANDLE;
    VkPipelineLayoutCreateInfo plci{VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO};
    if (vkCreatePipelineLayout(I.device, &plci, nullptr, &layout) != VK_SUCCESS) {
        for (auto m : modules) vkDestroyShaderModule(I.device, m, nullptr);
        return kInvalidPipelineHandle;
    }

    VkGraphicsPipelineCreateInfo gpci{VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO};
    gpci.stageCount = static_cast<u32>(stages.size());
    gpci.pStages = stages.data();
    gpci.pVertexInputState = &vi;
    gpci.pInputAssemblyState = &ia;
    gpci.pViewportState = &vp;
    gpci.pRasterizationState = &rs;
    gpci.pMultisampleState = &ms;
    gpci.pColorBlendState = &cb;
    gpci.pDynamicState = &ds;
    gpci.layout = layout;
    gpci.renderPass = I.render_pass;
    gpci.subpass = 0;

    VkPipeline pipeline = VK_NULL_HANDLE;
    auto gp_res = vkCreateGraphicsPipelines(I.device, VK_NULL_HANDLE, 1, &gpci,
                                             nullptr, &pipeline);
    for (auto m : modules) vkDestroyShaderModule(I.device, m, nullptr);
    if (gp_res != VK_SUCCESS) {
        vkDestroyPipelineLayout(I.device, layout, nullptr);
        Log::write(LogLevel::Error, "VulkanRHI",
                   "vkCreateGraphicsPipelines failed for `" + desc.name + "`: " +
                   std::to_string(gp_res));
        return kInvalidPipelineHandle;
    }

    PipelineHandle handle = static_cast<PipelineHandle>(I.pipelines.size());
    I.pipelines.push_back(Impl::PipelineSlot{ pipeline, layout, true });
    Log::write(LogLevel::Info, "VulkanRHI",
               "pipeline `" + desc.name + "` ready (handle=" + std::to_string(handle) + ")");
    return handle;
}

void VulkanRHI::destroy_pipeline(PipelineHandle handle) {
    if (!impl_ || handle == kInvalidPipelineHandle) return;
    auto& I = *impl_;
    if (handle >= I.pipelines.size()) return;
    auto& slot = I.pipelines[handle];
    if (!slot.alive) return;
    if (slot.pipeline) vkDestroyPipeline(I.device, slot.pipeline, nullptr);
    if (slot.layout)   vkDestroyPipelineLayout(I.device, slot.layout, nullptr);
    slot = {};
}

VkCommandBuffer VulkanRHI::current_command_buffer() const {
    if (!impl_ || !impl_->frame_in_progress) return VK_NULL_HANDLE;
    return impl_->command_buffers[impl_->current_frame];
}

VkExtent2D VulkanRHI::current_extent() const {
    return impl_ ? impl_->swapchain_extent : VkExtent2D{};
}

VkPipeline VulkanRHI::pipeline_for(PipelineHandle h) const {
    if (!impl_ || h == kInvalidPipelineHandle || h >= impl_->pipelines.size()) return VK_NULL_HANDLE;
    return impl_->pipelines[h].pipeline;
}

VkPipelineLayout VulkanRHI::pipeline_layout_for(PipelineHandle h) const {
    if (!impl_ || h == kInvalidPipelineHandle || h >= impl_->pipelines.size()) return VK_NULL_HANDLE;
    return impl_->pipelines[h].layout;
}

VkDevice         VulkanRHI::device() const           { return impl_ ? impl_->device : VK_NULL_HANDLE; }
VkPhysicalDevice VulkanRHI::physical_device() const  { return impl_ ? impl_->physical_device : VK_NULL_HANDLE; }
VkQueue          VulkanRHI::graphics_queue() const   { return impl_ ? impl_->graphics_queue : VK_NULL_HANDLE; }
uint32_t         VulkanRHI::graphics_queue_family() const { return impl_ ? impl_->graphics_family : 0; }
VkRenderPass     VulkanRHI::render_pass() const      { return impl_ ? impl_->render_pass : VK_NULL_HANDLE; }
VkFormat         VulkanRHI::swapchain_format() const { return impl_ ? impl_->swapchain_format : VK_FORMAT_UNDEFINED; }

void VulkanRHI::set_viewport_rect(std::optional<ViewportRect> rect) {
    if (impl_) impl_->viewport_override = rect;
}

bool VulkanRHI::resize(int width, int height) {
    if (!impl_) return false;
    auto& I = *impl_;
    I.target_width = width;
    I.target_height = height;
    vkDeviceWaitIdle(I.device);
    destroy_render_pass_and_framebuffers();
    destroy_swapchain();
    if (!create_swapchain()) return false;
    if (!create_render_pass_and_framebuffers()) return false;
    return true;
}

bool VulkanRHI::begin_frame_acquire() {
    if (!impl_) return false;
    auto& I = *impl_;

    vkWaitForFences(I.device, 1, &I.in_flight[I.current_frame], VK_TRUE, UINT64_MAX);

    VkResult acquire = vkAcquireNextImageKHR(
        I.device, I.swapchain, UINT64_MAX,
        I.image_available[I.current_frame], VK_NULL_HANDLE, &I.current_image);
    if (acquire == VK_ERROR_OUT_OF_DATE_KHR) {
        return false;
    }
    if (acquire != VK_SUCCESS && acquire != VK_SUBOPTIMAL_KHR) {
        Log::write(LogLevel::Error, "VulkanRHI",
                   "vkAcquireNextImageKHR: " + std::to_string(acquire));
        return false;
    }

    vkResetFences(I.device, 1, &I.in_flight[I.current_frame]);

    auto cb = I.command_buffers[I.current_frame];
    vkResetCommandBuffer(cb, 0);

    VkCommandBufferBeginInfo bi{VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO};
    if (vkBeginCommandBuffer(cb, &bi) != VK_SUCCESS) return false;

    I.frame_in_progress = true;
    return true;
}

void VulkanRHI::begin_render_pass() {
    if (!impl_ || !impl_->frame_in_progress) return;
    auto& I = *impl_;
    auto cb = I.command_buffers[I.current_frame];

    VkClearValue clear{};
    clear.color = {{0.086f, 0.114f, 0.184f, 1.0f}};
    VkRenderPassBeginInfo rpbi{VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO};
    rpbi.renderPass = I.render_pass;
    rpbi.framebuffer = I.framebuffers[I.current_image];
    rpbi.renderArea.offset = {0, 0};
    rpbi.renderArea.extent = I.swapchain_extent;
    rpbi.clearValueCount = 1;
    rpbi.pClearValues = &clear;
    vkCmdBeginRenderPass(cb, &rpbi, VK_SUBPASS_CONTENTS_INLINE);

    // Default dynamic viewport+scissor to full swap-chain extent so callers
    // can immediately bind a pipeline + draw without redoing it. The editor
    // overrides via set_viewport_rect to clip Vulkan to the panel rect under
    // the web UI; player leaves it default for full-window output.
    const float ext_w = static_cast<float>(I.swapchain_extent.width);
    const float ext_h = static_cast<float>(I.swapchain_extent.height);
    float vx = 0.0f, vy = 0.0f, vw = ext_w, vh = ext_h;
    if (I.viewport_override) {
        const auto& r = *I.viewport_override;
        vx = r.x * ext_w;
        vy = r.y * ext_h;
        vw = r.w * ext_w;
        vh = r.h * ext_h;
    }
    VkViewport viewport{};
    viewport.x = vx;
    viewport.y = vy;
    viewport.width  = vw;
    viewport.height = vh;
    viewport.minDepth = 0.0f;
    viewport.maxDepth = 1.0f;
    auto clamp_i32 = [](float f, int32_t lo, int32_t hi) {
        int32_t v = static_cast<int32_t>(f + 0.5f);
        return v < lo ? lo : (v > hi ? hi : v);
    };
    int32_t sx = clamp_i32(vx, 0, static_cast<int32_t>(I.swapchain_extent.width));
    int32_t sy = clamp_i32(vy, 0, static_cast<int32_t>(I.swapchain_extent.height));
    int32_t sw = clamp_i32(vx + vw, sx, static_cast<int32_t>(I.swapchain_extent.width)) - sx;
    int32_t sh = clamp_i32(vy + vh, sy, static_cast<int32_t>(I.swapchain_extent.height)) - sy;
    VkRect2D scissor{ {sx, sy}, { static_cast<uint32_t>(sw), static_cast<uint32_t>(sh) } };
    vkCmdSetViewport(cb, 0, 1, &viewport);
    vkCmdSetScissor(cb, 0, 1, &scissor);
}

bool VulkanRHI::begin_frame() {
    if (!begin_frame_acquire()) return false;
    begin_render_pass();
    return true;
}

void VulkanRHI::end_frame() {
    if (!impl_ || !impl_->frame_in_progress) return;
    auto& I = *impl_;
    auto cb = I.command_buffers[I.current_frame];
    vkCmdEndRenderPass(cb);
    if (vkEndCommandBuffer(cb) != VK_SUCCESS) return;

    VkPipelineStageFlags wait_stage = VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT;
    VkSubmitInfo submit{VK_STRUCTURE_TYPE_SUBMIT_INFO};
    submit.waitSemaphoreCount = 1;
    submit.pWaitSemaphores = &I.image_available[I.current_frame];
    submit.pWaitDstStageMask = &wait_stage;
    submit.commandBufferCount = 1;
    submit.pCommandBuffers = &cb;
    submit.signalSemaphoreCount = 1;
    submit.pSignalSemaphores = &I.render_finished[I.current_frame];
    vkQueueSubmit(I.graphics_queue, 1, &submit, I.in_flight[I.current_frame]);
}

bool VulkanRHI::present() {
    if (!impl_ || !impl_->frame_in_progress) return false;
    auto& I = *impl_;
    VkPresentInfoKHR pi{VK_STRUCTURE_TYPE_PRESENT_INFO_KHR};
    pi.waitSemaphoreCount = 1;
    pi.pWaitSemaphores = &I.render_finished[I.current_frame];
    pi.swapchainCount = 1;
    pi.pSwapchains = &I.swapchain;
    pi.pImageIndices = &I.current_image;
    VkResult r = vkQueuePresentKHR(I.graphics_queue, &pi);
    I.frame_in_progress = false;
    I.current_frame = (I.current_frame + 1) % kFramesInFlight;
    return r == VK_SUCCESS;
}

void VulkanRHI::wait_idle() {
    if (impl_ && impl_->device) vkDeviceWaitIdle(impl_->device);
}

void VulkanRHI::shutdown() {
    if (!initialized_) return;
    if (impl_) {
        auto& I = *impl_;
        if (I.device) vkDeviceWaitIdle(I.device);
        for (u32 i = 0; i < kFramesInFlight; ++i) {
            if (I.in_flight[i])       vkDestroyFence(I.device, I.in_flight[i], nullptr);
            if (I.render_finished[i]) vkDestroySemaphore(I.device, I.render_finished[i], nullptr);
            if (I.image_available[i]) vkDestroySemaphore(I.device, I.image_available[i], nullptr);
        }
        // Tear down all live pipelines.
        for (auto& slot : I.pipelines) {
            if (slot.alive) {
                if (slot.pipeline) vkDestroyPipeline(I.device, slot.pipeline, nullptr);
                if (slot.layout)   vkDestroyPipelineLayout(I.device, slot.layout, nullptr);
                slot = {};
            }
        }
        if (I.command_pool) vkDestroyCommandPool(I.device, I.command_pool, nullptr);
        destroy_render_pass_and_framebuffers();
        destroy_swapchain();
        if (I.surface)  vkDestroySurfaceKHR(I.instance, I.surface, nullptr);
        if (I.device)   vkDestroyDevice(I.device, nullptr);
        if (I.instance) vkDestroyInstance(I.instance, nullptr);
        impl_.reset();
    }
    initialized_ = false;
    Log::write(LogLevel::Info, "VulkanRHI", "shut down");
}

std::string VulkanRHI::device_name() const {
    return impl_ ? impl_->device_name_str : std::string("Vulkan (uninitialized)");
}

#else  // KEPLER_HAS_VULKAN

VulkanRHI::VulkanRHI() = default;
VulkanRHI::~VulkanRHI() { if (initialized_) shutdown(); }

bool VulkanRHI::initialize(const RHIConfig& config) {
    if (initialized_) return false;
    config_ = config;
    initialized_ = true;
    Log::write(LogLevel::Info, "VulkanRHI", "stub (no KEPLER_HAS_VULKAN)");
    return true;
}
void VulkanRHI::shutdown() { initialized_ = false; }
bool VulkanRHI::initialize_vulkan(const VulkanInitParams&) { return false; }
PipelineHandle VulkanRHI::create_pipeline(const PipelineDesc&) { return kInvalidPipelineHandle; }
void VulkanRHI::destroy_pipeline(PipelineHandle) {}
bool VulkanRHI::begin_frame() { return false; }
bool VulkanRHI::begin_frame_acquire() { return false; }
void VulkanRHI::begin_render_pass() {}
void VulkanRHI::end_frame() {}
bool VulkanRHI::present() { return false; }
bool VulkanRHI::resize(int, int) { return false; }
void VulkanRHI::set_viewport_rect(std::optional<ViewportRect>) {}
void VulkanRHI::wait_idle() {}
std::string VulkanRHI::device_name() const { return "Vulkan (stub)"; }

#endif

} // namespace kepler::render
