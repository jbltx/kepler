#include "kepler/project/loader.hpp"
#include "kepler/core/log.hpp"

#include <yaml-cpp/yaml.h>

namespace kepler::project {

namespace {

constexpr const char* kTag = "project";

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
