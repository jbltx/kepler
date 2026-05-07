#include "kepler/project/loader.hpp"
#include "kepler/core/log.hpp"

#include <yaml-cpp/yaml.h>

#include <algorithm>
#include <cctype>

namespace kepler::project {

namespace {

constexpr const char* kTag = "project";

std::string to_lower(std::string s) {
    std::transform(s.begin(), s.end(), s.begin(),
                   [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
    return s;
}

bool cull_mode_from_string(const std::string& s, CullMode& out) {
    auto t = to_lower(s);
    if (t == "none")  { out = CullMode::None;  return true; }
    if (t == "front") { out = CullMode::Front; return true; }
    if (t == "back")  { out = CullMode::Back;  return true; }
    return false;
}

bool front_face_from_string(const std::string& s, FrontFace& out) {
    auto t = to_lower(s);
    if (t == "cw" || t == "clockwise")                 { out = FrontFace::Clockwise;        return true; }
    if (t == "ccw" || t == "counter_clockwise" ||
        t == "counterclockwise")                       { out = FrontFace::CounterClockwise; return true; }
    return false;
}

bool topology_from_string(const std::string& s, Topology& out) {
    auto t = to_lower(s);
    if (t == "triangle_list" || t == "triangles") { out = Topology::TriangleList;  return true; }
    if (t == "triangle_strip")                    { out = Topology::TriangleStrip; return true; }
    if (t == "line_list" || t == "lines")         { out = Topology::LineList;      return true; }
    if (t == "line_strip")                        { out = Topology::LineStrip;     return true; }
    if (t == "point_list" || t == "points")       { out = Topology::PointList;     return true; }
    return false;
}

void read_raster_state(const YAML::Node& node, RasterStateDef& out, const std::string& ctx) {
    if (!node) return;  // entire block is optional
    if (!node.IsMap()) {
        Log::write(LogLevel::Warn, kTag, ctx + ": rasterization is not a map; using defaults");
        return;
    }
    if (auto n = node["cull_mode"]; n && n.IsScalar()) {
        if (!cull_mode_from_string(n.as<std::string>(), out.cull_mode)) {
            Log::write(LogLevel::Warn, kTag,
                       ctx + ": unknown cull_mode `" + n.as<std::string>() + "`; keeping default");
        }
    }
    if (auto n = node["front_face"]; n && n.IsScalar()) {
        if (!front_face_from_string(n.as<std::string>(), out.front_face)) {
            Log::write(LogLevel::Warn, kTag,
                       ctx + ": unknown front_face `" + n.as<std::string>() + "`; keeping default");
        }
    }
    if (auto n = node["topology"]; n && n.IsScalar()) {
        if (!topology_from_string(n.as<std::string>(), out.topology)) {
            Log::write(LogLevel::Warn, kTag,
                       ctx + ": unknown topology `" + n.as<std::string>() + "`; keeping default");
        }
    }
    if (auto n = node["depth_clamp"]; n && n.IsScalar()) out.depth_clamp = n.as<bool>(out.depth_clamp);
    if (auto n = node["wireframe"];   n && n.IsScalar()) out.wireframe   = n.as<bool>(out.wireframe);
}

bool read_shader_ref(const YAML::Node& node, ShaderRef& out, const std::string& ctx) {
    if (!node || !node.IsMap()) {
        Log::write(LogLevel::Error, kTag, ctx + ": expected map (source, entry)");
        return false;
    }
    auto src = node["source"];
    auto ent = node["entry"];
    if (!src || !src.IsScalar() || !ent || !ent.IsScalar()) {
        Log::write(LogLevel::Error, kTag, ctx + ": missing source/entry");
        return false;
    }
    out.source = src.as<std::string>();
    out.entry  = ent.as<std::string>();
    return true;
}

bool read_pipelines(const YAML::Node& node, std::vector<PipelineDef>& out) {
    if (!node) return true;  // pipelines section is optional
    if (!node.IsMap()) {
        Log::write(LogLevel::Error, kTag, "render.pipelines: expected map");
        return false;
    }
    for (auto it = node.begin(); it != node.end(); ++it) {
        PipelineDef p;
        p.name = it->first.as<std::string>();
        const auto& body = it->second;
        if (!read_shader_ref(body["vertex_shader"],   p.vertex,   "pipeline " + p.name + " vertex_shader"))   return false;
        if (!read_shader_ref(body["fragment_shader"], p.fragment, "pipeline " + p.name + " fragment_shader")) return false;
        read_raster_state(body["rasterization"], p.rasterization, "pipeline " + p.name);
        out.push_back(std::move(p));
    }
    return true;
}

} // namespace

std::optional<Project> load_project(const std::filesystem::path& path) {
    namespace fs = std::filesystem;
    std::error_code ec;
    fs::path file = path;
    if (fs::is_directory(path, ec)) file = path / "kepler.yaml";
    if (!fs::exists(file, ec)) {
        Log::write(LogLevel::Error, kTag, "kepler.yaml not found at " + file.string());
        return std::nullopt;
    }

    YAML::Node root_node;
    try {
        root_node = YAML::LoadFile(file.string());
    } catch (const std::exception& e) {
        Log::write(LogLevel::Error, kTag, std::string("YAML parse error: ") + e.what());
        return std::nullopt;
    }

    if (!root_node.IsMap()) {
        Log::write(LogLevel::Error, kTag, "kepler.yaml: top-level must be a map");
        return std::nullopt;
    }

    Project p;
    p.root = fs::canonical(file.parent_path(), ec);
    if (ec) p.root = file.parent_path();

    auto name_node = root_node["name"];
    if (!name_node || !name_node.IsScalar()) {
        Log::write(LogLevel::Error, kTag, "kepler.yaml: missing required `name`");
        return std::nullopt;
    }
    p.name = name_node.as<std::string>();
    if (auto n = root_node["description"];   n && n.IsScalar()) p.description    = n.as<std::string>();
    if (auto n = root_node["kepler_version"]; n && n.IsScalar()) p.kepler_version = n.as<std::string>();

    if (auto startup = root_node["startup"]) {
        if (auto scene = startup["scene"]; scene && scene.IsScalar()) {
            p.startup_scene = scene.as<std::string>();
        }
    }

    if (auto render = root_node["render"]) {
        if (!read_pipelines(render["pipelines"], p.pipelines)) return std::nullopt;
    }

    Log::write(LogLevel::Info, kTag,
               "loaded `" + p.name + "` from " + p.root.string() +
               " (" + std::to_string(p.pipelines.size()) + " pipelines)");
    return p;
}

} // namespace kepler::project
