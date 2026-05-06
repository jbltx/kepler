#include "kepler/scene/loader.hpp"
#include "kepler/core/log.hpp"

#include <yaml-cpp/yaml.h>

namespace kepler::scene {

namespace {

constexpr const char* kTag = "scene";

bool parse_vec3(const YAML::Node& n, Vec3& out, const std::string& ctx) {
    if (!n) return true;  // missing → keep default
    if (!n.IsSequence() || n.size() != 3) {
        Log::write(LogLevel::Error, kTag, ctx + ": expected [x, y, z]");
        return false;
    }
    out.x = n[0].as<float>();
    out.y = n[1].as<float>();
    out.z = n[2].as<float>();
    return true;
}

bool parse_transform(const YAML::Node& n, TransformDef& out) {
    if (!n.IsMap()) {
        Log::write(LogLevel::Error, kTag, "transform: expected map");
        return false;
    }
    if (!parse_vec3(n["position"], out.position, "transform.position")) return false;
    if (!parse_vec3(n["scale"],    out.scale,    "transform.scale"))    return false;
    // Rotation as quaternion [w, x, y, z] — treat as optional for now.
    if (auto r = n["rotation"]; r && r.IsSequence() && r.size() == 4) {
        out.rotation = Quat(r[0].as<float>(), r[1].as<float>(), r[2].as<float>(), r[3].as<float>());
    }
    return true;
}

bool parse_mesh(const YAML::Node& n, MeshDef& out) {
    if (!n.IsMap()) {
        Log::write(LogLevel::Error, kTag, "mesh: expected map");
        return false;
    }
    auto pipe = n["pipeline"];
    if (!pipe || !pipe.IsScalar()) {
        Log::write(LogLevel::Error, kTag, "mesh.pipeline: required string");
        return false;
    }
    out.pipeline = pipe.as<std::string>();
    if (auto vc = n["vertex_count"]; vc && vc.IsScalar()) {
        out.vertex_count = vc.as<u32>();
    }
    return true;
}

bool parse_entity(const YAML::Node& n, EntityDef& out) {
    if (!n.IsMap()) {
        Log::write(LogLevel::Error, kTag, "entity: expected map");
        return false;
    }
    auto name_n = n["name"];
    if (!name_n || !name_n.IsScalar()) {
        Log::write(LogLevel::Error, kTag, "entity: missing required `name`");
        return false;
    }
    out.name = name_n.as<std::string>();

    // Components are listed under `components:` as a sequence of single-key
    // maps so each entry reads as `<componentType>: { ...fields }`.
    auto comps = n["components"];
    if (comps && !comps.IsSequence()) {
        Log::write(LogLevel::Error, kTag, "entity " + out.name + ": components must be a sequence");
        return false;
    }
    if (comps) {
        for (const auto& c : comps) {
            if (!c.IsMap() || c.size() != 1) {
                Log::write(LogLevel::Error, kTag, "entity " + out.name + ": each component must be { Type: {...} }");
                return false;
            }
            const auto kv = c.begin();
            const auto type = kv->first.as<std::string>();
            if (type == "transform") {
                TransformDef t{};
                if (!parse_transform(kv->second, t)) return false;
                out.transform = t;
            } else if (type == "mesh") {
                MeshDef m{};
                if (!parse_mesh(kv->second, m)) return false;
                out.mesh = m;
            } else {
                Log::write(LogLevel::Warn, kTag,
                           "entity " + out.name + ": unknown component `" + type + "` (ignored)");
            }
        }
    }
    return true;
}

} // namespace

std::optional<SceneDef> load_scene(const std::filesystem::path& path) {
    std::error_code ec;
    if (!std::filesystem::exists(path, ec)) {
        Log::write(LogLevel::Error, kTag, "scene file not found: " + path.string());
        return std::nullopt;
    }

    YAML::Node root;
    try {
        root = YAML::LoadFile(path.string());
    } catch (const std::exception& e) {
        Log::write(LogLevel::Error, kTag, std::string("YAML parse error: ") + e.what());
        return std::nullopt;
    }

    if (!root.IsMap()) {
        Log::write(LogLevel::Error, kTag, path.string() + ": top-level must be a map");
        return std::nullopt;
    }

    auto entities_node = root["entities"];
    if (!entities_node || !entities_node.IsSequence()) {
        Log::write(LogLevel::Error, kTag, path.string() + ": missing `entities` sequence");
        return std::nullopt;
    }

    SceneDef out;
    for (const auto& en : entities_node) {
        EntityDef e;
        if (!parse_entity(en, e)) return std::nullopt;
        out.entities.push_back(std::move(e));
    }

    Log::write(LogLevel::Info, kTag,
               "loaded scene " + path.string() + " (" +
               std::to_string(out.entities.size()) + " entities)");
    return out;
}

} // namespace kepler::scene
