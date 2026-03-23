#include <gtest/gtest.h>
#include "kepler/render/shader_compiler.hpp"

using namespace kepler::render;
using namespace kepler;

TEST(ShaderCompiler, CompileValidHLSLtoSPIRV) {
    ShaderCompiler compiler;
    ShaderCompileRequest req;
    req.name = "test_shader";
    req.source = "float4 main() : SV_Target { return float4(1,0,0,1); }";
    req.source_language = ShaderLanguage::HLSL;
    req.target = ShaderTarget::SPIRV_Vulkan;
    req.entry_point = "main";

    auto result = compiler.compile(req);
    EXPECT_TRUE(result.success);
    EXPECT_FALSE(result.bytecode.empty());
    EXPECT_TRUE(result.errors.empty());
    EXPECT_FALSE(result.warnings.empty());
    EXPECT_FALSE(result.target_info.empty());
}

TEST(ShaderCompiler, CompileUnsupportedPathReturnsError) {
    ShaderCompiler compiler;
    ShaderCompileRequest req;
    req.name = "bad_path";
    req.source = "void main() {}";
    req.source_language = ShaderLanguage::MSL;
    req.target = ShaderTarget::DXIL_DX12;
    req.entry_point = "main";

    auto result = compiler.compile(req);
    EXPECT_FALSE(result.success);
    EXPECT_FALSE(result.errors.empty());
}

TEST(ShaderCompiler, CompileEmptySourceReturnsError) {
    ShaderCompiler compiler;
    ShaderCompileRequest req;
    req.name = "empty";
    req.source = "";
    req.source_language = ShaderLanguage::HLSL;
    req.target = ShaderTarget::SPIRV_Vulkan;
    req.entry_point = "main";

    auto result = compiler.compile(req);
    EXPECT_FALSE(result.success);
    EXPECT_FALSE(result.errors.empty());
}

TEST(ShaderCompiler, CompileEmptyEntryPointReturnsError) {
    ShaderCompiler compiler;
    ShaderCompileRequest req;
    req.name = "no_entry";
    req.source = "float4 main() : SV_Target { return 0; }";
    req.source_language = ShaderLanguage::HLSL;
    req.target = ShaderTarget::SPIRV_Vulkan;
    req.entry_point = "";

    auto result = compiler.compile(req);
    EXPECT_FALSE(result.success);
    EXPECT_FALSE(result.errors.empty());
}

TEST(ShaderCompiler, IsPathSupportedHLSL) {
    ShaderCompiler compiler;
    EXPECT_TRUE(compiler.is_path_supported(ShaderLanguage::HLSL, ShaderTarget::SPIRV_Vulkan));
    EXPECT_TRUE(compiler.is_path_supported(ShaderLanguage::HLSL, ShaderTarget::DXIL_DX12));
    EXPECT_TRUE(compiler.is_path_supported(ShaderLanguage::HLSL, ShaderTarget::MSL_Metal));
    EXPECT_TRUE(compiler.is_path_supported(ShaderLanguage::HLSL, ShaderTarget::WGSL_WebGPU));
}

TEST(ShaderCompiler, IsPathSupportedGLSL) {
    ShaderCompiler compiler;
    EXPECT_TRUE(compiler.is_path_supported(ShaderLanguage::GLSL, ShaderTarget::SPIRV_Vulkan));
    EXPECT_FALSE(compiler.is_path_supported(ShaderLanguage::GLSL, ShaderTarget::DXIL_DX12));
}

TEST(ShaderCompiler, IsPathUnsupported) {
    ShaderCompiler compiler;
    EXPECT_FALSE(compiler.is_path_supported(ShaderLanguage::MSL, ShaderTarget::SPIRV_Vulkan));
    EXPECT_FALSE(compiler.is_path_supported(ShaderLanguage::WGSL, ShaderTarget::DXIL_DX12));
}

TEST(ShaderCompiler, SupportedPathsCount) {
    ShaderCompiler compiler;
    auto paths = compiler.supported_paths();
    EXPECT_EQ(paths.size(), 5u);
}

TEST(ShaderCompiler, LanguageNames) {
    EXPECT_STREQ(ShaderCompiler::language_name(ShaderLanguage::HLSL), "HLSL");
    EXPECT_STREQ(ShaderCompiler::language_name(ShaderLanguage::GLSL), "GLSL");
    EXPECT_STREQ(ShaderCompiler::language_name(ShaderLanguage::MSL), "MSL");
    EXPECT_STREQ(ShaderCompiler::language_name(ShaderLanguage::WGSL), "WGSL");
}

TEST(ShaderCompiler, TargetNames) {
    EXPECT_STREQ(ShaderCompiler::target_name(ShaderTarget::SPIRV_Vulkan), "SPIR-V (Vulkan)");
    EXPECT_STREQ(ShaderCompiler::target_name(ShaderTarget::DXIL_DX12), "DXIL (DX12)");
    EXPECT_STREQ(ShaderCompiler::target_name(ShaderTarget::MSL_Metal), "MSL (Metal)");
    EXPECT_STREQ(ShaderCompiler::target_name(ShaderTarget::WGSL_WebGPU), "WGSL (WebGPU)");
}

TEST(ShaderCompiler, BytecodeContainsMagic) {
    ShaderCompiler compiler;
    ShaderCompileRequest req;
    req.name = "magic_test";
    req.source = "void main() {}";
    req.source_language = ShaderLanguage::HLSL;
    req.target = ShaderTarget::DXIL_DX12;
    req.entry_point = "main";

    auto result = compiler.compile(req);
    ASSERT_TRUE(result.success);
    ASSERT_GE(result.bytecode.size(), 4u);
    EXPECT_EQ(result.bytecode[0], 0x4B); // 'K'
    EXPECT_EQ(result.bytecode[1], 0x45); // 'E'
    EXPECT_EQ(result.bytecode[2], 0x50); // 'P'
    EXPECT_EQ(result.bytecode[3], 0x4C); // 'L'
}
