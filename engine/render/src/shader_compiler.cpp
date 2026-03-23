#include "kepler/render/shader_compiler.hpp"
#include "kepler/core/log.hpp"

namespace kepler::render {

ShaderCompileResult ShaderCompiler::compile(const ShaderCompileRequest& request) const {
    ShaderCompileResult result;

    // Validate the compilation path
    if (!is_path_supported(request.source_language, request.target)) {
        result.success = false;
        result.errors.push_back(
            std::string("Unsupported compilation path: ") +
            language_name(request.source_language) + " -> " +
            target_name(request.target));
        return result;
    }

    // Validate inputs
    if (request.source.empty()) {
        result.success = false;
        result.errors.push_back("Empty shader source");
        return result;
    }

    if (request.entry_point.empty()) {
        result.success = false;
        result.errors.push_back("Empty entry point");
        return result;
    }

    // Stub: generate placeholder bytecode
    // In production, this would call DXC, SPIRV-Cross, or Tint
    Log::write(LogLevel::Info, "ShaderCompiler",
        "Compiling '" + request.name + "' (" +
        language_name(request.source_language) + " -> " +
        target_name(request.target) + ")");

    result.success = true;
    result.target_info = target_name(request.target);
    result.warnings.push_back("Stub compiler: no actual compilation performed");

    // Generate placeholder bytecode (magic bytes + source hash)
    result.bytecode = { 0x4B, 0x45, 0x50, 0x4C }; // "KEPL" magic
    for (char c : request.name) {
        result.bytecode.push_back(static_cast<u8>(c));
    }

    return result;
}

bool ShaderCompiler::is_path_supported(ShaderLanguage source, ShaderTarget target) const {
    // Supported compilation paths:
    // HLSL -> SPIRV_Vulkan (via DXC + SPIRV-Cross)
    // HLSL -> DXIL_DX12 (via DXC)
    // HLSL -> MSL_Metal (via DXC + SPIRV-Cross + MSL backend)
    // HLSL -> WGSL_WebGPU (via Tint)
    // GLSL -> SPIRV_Vulkan (via glslang)

    if (source == ShaderLanguage::HLSL) return true; // HLSL can target anything
    if (source == ShaderLanguage::GLSL && target == ShaderTarget::SPIRV_Vulkan) return true;
    return false;
}

std::vector<std::pair<ShaderLanguage, ShaderTarget>> ShaderCompiler::supported_paths() const {
    return {
        { ShaderLanguage::HLSL, ShaderTarget::SPIRV_Vulkan },
        { ShaderLanguage::HLSL, ShaderTarget::DXIL_DX12 },
        { ShaderLanguage::HLSL, ShaderTarget::MSL_Metal },
        { ShaderLanguage::HLSL, ShaderTarget::WGSL_WebGPU },
        { ShaderLanguage::GLSL, ShaderTarget::SPIRV_Vulkan },
    };
}

const char* ShaderCompiler::language_name(ShaderLanguage lang) {
    switch (lang) {
        case ShaderLanguage::HLSL: return "HLSL";
        case ShaderLanguage::GLSL: return "GLSL";
        case ShaderLanguage::MSL:  return "MSL";
        case ShaderLanguage::WGSL: return "WGSL";
        default: return "Unknown";
    }
}

const char* ShaderCompiler::target_name(ShaderTarget target) {
    switch (target) {
        case ShaderTarget::SPIRV_Vulkan: return "SPIR-V (Vulkan)";
        case ShaderTarget::DXIL_DX12:   return "DXIL (DX12)";
        case ShaderTarget::MSL_Metal:   return "MSL (Metal)";
        case ShaderTarget::WGSL_WebGPU: return "WGSL (WebGPU)";
        default: return "Unknown";
    }
}

} // namespace kepler::render
