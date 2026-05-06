#pragma once

#include "kepler/core/types.hpp"

#include <string>
#include <vector>

namespace kepler::render {

enum class ShaderStage { Vertex, Fragment, Compute, Geometry, TessControl, TessEval };

struct ShaderModule {
    std::string name;
    ShaderStage stage;
    std::string entry_point = "main";  ///< HLSL: VSMain/PSMain; GLSL: main
    std::vector<u8> bytecode;          ///< raw SPIR-V words
};

enum class PrimitiveTopology { TriangleList, TriangleStrip, LineList, LineStrip, PointList };
enum class CullMode { None, Front, Back };
enum class FrontFace { Clockwise, CounterClockwise };
enum class CompareOp { Never, Less, Equal, LessOrEqual, Greater, NotEqual, GreaterOrEqual, Always };
enum class BlendFactor { Zero, One, SrcAlpha, OneMinusSrcAlpha, DstAlpha, OneMinusDstAlpha };
enum class BlendOp { Add, Subtract, ReverseSubtract, Min, Max };

struct RasterizationState {
    PrimitiveTopology topology = PrimitiveTopology::TriangleList;
    CullMode cull_mode = CullMode::Back;
    FrontFace front_face = FrontFace::CounterClockwise;
    bool depth_clamp = false;
    bool wireframe = false;
};

struct DepthStencilState {
    bool depth_test = true;
    bool depth_write = true;
    CompareOp depth_compare = CompareOp::Less;
};

struct BlendState {
    bool enabled = false;
    BlendFactor src_color = BlendFactor::SrcAlpha;
    BlendFactor dst_color = BlendFactor::OneMinusSrcAlpha;
    BlendOp color_op = BlendOp::Add;
    BlendFactor src_alpha = BlendFactor::One;
    BlendFactor dst_alpha = BlendFactor::Zero;
    BlendOp alpha_op = BlendOp::Add;
};

struct PipelineDesc {
    std::string name;
    std::vector<ShaderModule> shaders;
    RasterizationState rasterization;
    DepthStencilState depth_stencil;
    BlendState blend;
};

} // namespace kepler::render
