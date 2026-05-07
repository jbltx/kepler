#pragma once

#include "kepler/project/project.hpp"
#include "kepler/render/pipeline.hpp"

namespace kepler::project {

inline render::CullMode to_render(CullMode m) {
    switch (m) {
        case CullMode::None:  return render::CullMode::None;
        case CullMode::Front: return render::CullMode::Front;
        case CullMode::Back:  return render::CullMode::Back;
    }
    return render::CullMode::Back;
}

inline render::FrontFace to_render(FrontFace f) {
    return f == FrontFace::Clockwise
        ? render::FrontFace::Clockwise
        : render::FrontFace::CounterClockwise;
}

inline render::PrimitiveTopology to_render(Topology t) {
    switch (t) {
        case Topology::TriangleList:  return render::PrimitiveTopology::TriangleList;
        case Topology::TriangleStrip: return render::PrimitiveTopology::TriangleStrip;
        case Topology::LineList:      return render::PrimitiveTopology::LineList;
        case Topology::LineStrip:     return render::PrimitiveTopology::LineStrip;
        case Topology::PointList:     return render::PrimitiveTopology::PointList;
    }
    return render::PrimitiveTopology::TriangleList;
}

inline void apply_to(const RasterStateDef& src, render::RasterizationState& dst) {
    dst.cull_mode  = to_render(src.cull_mode);
    dst.front_face = to_render(src.front_face);
    dst.topology   = to_render(src.topology);
    dst.depth_clamp = src.depth_clamp;
    dst.wireframe   = src.wireframe;
}

} // namespace kepler::project
