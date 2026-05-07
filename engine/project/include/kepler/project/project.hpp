#pragma once

#include <filesystem>
#include <string>
#include <vector>

namespace kepler::project {

/// Reference to a shader entry point inside a single source file.
struct ShaderRef {
    std::filesystem::path source;  ///< Project-relative HLSL source
    std::string entry;             ///< Entry-point function name (e.g. VSMain)
};

/// Mirror of `kepler::render::CullMode`. Kept separate so `kepler::project`
/// does not depend on `kepler::render`; consumers translate via
/// `kepler/project/render_interop.hpp`.
enum class CullMode { None, Front, Back };
enum class FrontFace { Clockwise, CounterClockwise };
enum class Topology { TriangleList, TriangleStrip, LineList, LineStrip, PointList };

struct RasterStateDef {
    CullMode cull_mode = CullMode::Back;
    FrontFace front_face = FrontFace::CounterClockwise;
    Topology topology = Topology::TriangleList;
    bool depth_clamp = false;
    bool wireframe = false;
};

/// One render pipeline declared by the project. The cook step compiles the
/// referenced shaders and the player/editor builds a VkPipeline at startup.
struct PipelineDef {
    std::string name;          ///< Looked up by MeshComponent.pipeline_name
    ShaderRef   vertex;
    ShaderRef   fragment;
    RasterStateDef rasterization;  ///< Optional `rasterization:` block; defaults if omitted.
};

/// In-memory model of `kepler.yaml`. Paths inside this struct are stored
/// project-relative; resolve via `Project::resolve(path)` to get an absolute
/// path on disk.
struct Project {
    std::string name;
    std::string description;
    std::string kepler_version;

    std::filesystem::path startup_scene;     ///< project-relative
    std::vector<PipelineDef> pipelines;

    std::filesystem::path root;              ///< absolute path to project dir

    /// Resolve a project-relative path to an absolute path.
    [[nodiscard]] std::filesystem::path resolve(const std::filesystem::path& rel) const {
        return rel.is_absolute() ? rel : (root / rel);
    }

    /// Standard cooked-output directory (`<root>/.kepler/cooked`).
    [[nodiscard]] std::filesystem::path cooked_dir() const {
        return root / ".kepler" / "cooked";
    }
};

} // namespace kepler::project
