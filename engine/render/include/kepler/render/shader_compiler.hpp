#pragma once
#include "kepler/render/rhi.hpp"
#include "kepler/core/types.hpp"

#include <string>
#include <vector>
#include <optional>

namespace kepler::render {

/// Source shader language.
enum class ShaderLanguage {
    HLSL,      // DirectX High Level Shading Language
    GLSL,      // OpenGL Shading Language
    MSL,       // Metal Shading Language
    WGSL       // WebGPU Shading Language
};

/// Intermediate representation format.
enum class ShaderIR {
    SPIRV,     // SPIR-V binary
    DXIL,      // DirectX Intermediate Language
    AIR        // Apple Intermediate Representation
};

/// Target format for the compiled shader.
enum class ShaderTarget {
    SPIRV_Vulkan,
    DXIL_DX12,
    MSL_Metal,
    WGSL_WebGPU
};

/// Result of a shader compilation attempt.
struct ShaderCompileResult {
    bool success = false;
    std::vector<u8> bytecode;
    std::vector<std::string> warnings;
    std::vector<std::string> errors;
    std::string target_info;
};

/// Describes a shader to compile.
struct ShaderCompileRequest {
    std::string name;
    std::string source;
    ShaderLanguage source_language = ShaderLanguage::HLSL;
    ShaderTarget target = ShaderTarget::SPIRV_Vulkan;
    std::string entry_point = "main";
    std::string profile;  // e.g., "vs_6_0", "ps_6_0"
};

/// Skeleton for cross-platform shader compilation.
/// In production, this would integrate with DXC, SPIRV-Cross, or Tint.
class ShaderCompiler {
public:
    /// Compile a shader from source to target format.
    /// This is a stub that validates the request and returns a placeholder result.
    ShaderCompileResult compile(const ShaderCompileRequest& request) const;

    /// Check if a source→target path is supported.
    bool is_path_supported(ShaderLanguage source, ShaderTarget target) const;

    /// Get all supported compilation paths.
    std::vector<std::pair<ShaderLanguage, ShaderTarget>> supported_paths() const;

    /// Get a human-readable name for a shader language.
    static const char* language_name(ShaderLanguage lang);

    /// Get a human-readable name for a shader target.
    static const char* target_name(ShaderTarget target);
};

} // namespace kepler::render
