#pragma once

#include "kepler/core/types.hpp"

#include <string>

namespace kepler::render {

enum class TextureFormat { RGBA8, BGRA8, R8, RG8, RGBA16F, RGBA32F, Depth24Stencil8, Depth32F };

enum class TextureUsage : u32 {
    Sampled     = 1,
    Storage     = 2,
    RenderTarget = 4,
    DepthStencil = 8,
    TransferSrc = 16,
    TransferDst = 32
};

inline TextureUsage operator|(TextureUsage a, TextureUsage b) {
    return static_cast<TextureUsage>(static_cast<u32>(a) | static_cast<u32>(b));
}

inline TextureUsage operator&(TextureUsage a, TextureUsage b) {
    return static_cast<TextureUsage>(static_cast<u32>(a) & static_cast<u32>(b));
}

enum class BufferUsage : u32 {
    Vertex      = 1,
    Index       = 2,
    Uniform     = 4,
    Storage     = 8,
    TransferSrc = 16,
    TransferDst = 32
};

inline BufferUsage operator|(BufferUsage a, BufferUsage b) {
    return static_cast<BufferUsage>(static_cast<u32>(a) | static_cast<u32>(b));
}

inline BufferUsage operator&(BufferUsage a, BufferUsage b) {
    return static_cast<BufferUsage>(static_cast<u32>(a) & static_cast<u32>(b));
}

struct TextureDesc {
    std::string name;
    u32 width = 1;
    u32 height = 1;
    u32 depth = 1;
    u32 mip_levels = 1;
    TextureFormat format = TextureFormat::RGBA8;
    TextureUsage usage = TextureUsage::Sampled;
};

struct BufferDesc {
    std::string name;
    u64 size = 0;
    BufferUsage usage = BufferUsage::Vertex;
};

using ResourceHandle = u64;
constexpr ResourceHandle INVALID_RESOURCE = 0;

} // namespace kepler::render
