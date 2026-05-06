#include "kepler/cook/cook.hpp"
#include "kepler/core/log.hpp"
#include "kepler/project/loader.hpp"
#include "kepler/scene/loader.hpp"
#include "kepler/assets/content_hash.hpp"

#include <yaml-cpp/yaml.h>

#include <chrono>
#include <cstdlib>
#include <ctime>
#include <fstream>
#include <sstream>
#include <unordered_map>

namespace kepler::cook {

namespace {

constexpr const char* kTag = "cook";

#if defined(KEPLER_GLSLANG_PATH)
constexpr const char* kBuiltinGlslangPath = KEPLER_GLSLANG_PATH;
#else
constexpr const char* kBuiltinGlslangPath = "";
#endif

std::string iso8601_utc_now() {
    using clock = std::chrono::system_clock;
    auto now = clock::to_time_t(clock::now());
    std::tm tm_utc{};
    gmtime_r(&now, &tm_utc);
    char buf[32];
    std::strftime(buf, sizeof(buf), "%Y-%m-%dT%H:%M:%SZ", &tm_utc);
    return buf;
}

bool run_glslang(const std::filesystem::path& glslang,
                 const std::string& stage,
                 const std::string& entry,
                 const std::filesystem::path& input,
                 const std::filesystem::path& output) {
    // glslang-standalone -D -V -S <stage> -e <entry> <input> -o <output>
    std::ostringstream cmd;
    cmd << '"' << glslang.string() << "\" -D -V -S " << stage
        << " -e " << entry
        << " \"" << input.string() << "\""
        << " -o \"" << output.string() << "\"";
    int rc = std::system(cmd.str().c_str());
    if (rc != 0) {
        Log::write(LogLevel::Error, kTag,
                   "glslang failed (rc=" + std::to_string(rc) + "): " + cmd.str());
        return false;
    }
    return true;
}

void emit_artifact(YAML::Emitter& y, const CookedArtifact& a) {
    y << YAML::BeginMap;
    y << YAML::Key << "kind"           << YAML::Value << a.kind;
    y << YAML::Key << "input"          << YAML::Value << a.input_relative;
    y << YAML::Key << "input_hash"     << YAML::Value << a.input_hash;
    y << YAML::Key << "output"         << YAML::Value << a.output_relative;
    y << YAML::EndMap;
}

} // namespace

bool CookManifest::save(const std::filesystem::path& dir) const {
    std::error_code ec;
    std::filesystem::create_directories(dir, ec);
    YAML::Emitter y;
    y << YAML::BeginMap;
    y << YAML::Key << "project_name" << YAML::Value << project_name;
    y << YAML::Key << "cooked_at"    << YAML::Value << cooked_at;
    y << YAML::Key << "artifacts"    << YAML::Value << YAML::BeginSeq;
    for (const auto& a : artifacts) emit_artifact(y, a);
    y << YAML::EndSeq << YAML::EndMap;

    std::ofstream out(dir / "manifest.yaml");
    if (!out) return false;
    out << y.c_str() << "\n";
    return true;
}

std::optional<CookManifest> CookManifest::load(const std::filesystem::path& dir) {
    auto file = dir / "manifest.yaml";
    if (!std::filesystem::exists(file)) return std::nullopt;
    YAML::Node root;
    try { root = YAML::LoadFile(file.string()); }
    catch (...) { return std::nullopt; }
    if (!root.IsMap()) return std::nullopt;

    CookManifest m;
    if (auto n = root["project_name"]; n) m.project_name = n.as<std::string>("");
    if (auto n = root["cooked_at"];    n) m.cooked_at    = n.as<std::string>("");
    if (auto arts = root["artifacts"]; arts && arts.IsSequence()) {
        for (const auto& a : arts) {
            CookedArtifact ca;
            ca.kind            = a["kind"].as<std::string>("");
            ca.input_relative  = a["input"].as<std::string>("");
            ca.input_hash      = a["input_hash"].as<std::string>("");
            ca.output_relative = a["output"].as<std::string>("");
            m.artifacts.push_back(std::move(ca));
        }
    }
    return m;
}

std::optional<CookManifest> cook(const CookOptions& options) {
    namespace fs = std::filesystem;

    auto project = project::load_project(options.project_root);
    if (!project) {
        Log::write(LogLevel::Error, kTag, "failed to load project at " + options.project_root.string());
        return std::nullopt;
    }

    fs::path output = options.output_dir;
    if (output.empty()) output = project->cooked_dir();
    fs::create_directories(output / "shaders");
    fs::create_directories(output / "scenes");

    fs::path glslang = options.glslang_executable;
    if (glslang.empty()) glslang = kBuiltinGlslangPath;
    if (glslang.empty() || !fs::exists(glslang)) {
        Log::write(LogLevel::Error, kTag, "no glslang executable available");
        return std::nullopt;
    }

    // Index previous manifest by input_relative for hash skipping.
    std::unordered_map<std::string, std::string> prev_hash;
    if (!options.force) {
        if (auto prev = CookManifest::load(output)) {
            for (const auto& a : prev->artifacts) {
                prev_hash[a.input_relative] = a.input_hash;
            }
        }
    }

    CookManifest manifest;
    manifest.project_name = project->name;
    manifest.cooked_at = iso8601_utc_now();

    int compiled = 0, skipped = 0, scenes = 0;

    auto record_and_compile = [&](const std::string& kind,
                                   const fs::path& src_rel,
                                   const fs::path& abs_src,
                                   const std::string& stage,
                                   const std::string& entry,
                                   const fs::path& abs_out,
                                   const fs::path& out_rel) -> bool {
        std::string hash = assets::ContentHash::compute_file(abs_src.string());
        bool needs = options.force ||
                     !fs::exists(abs_out) ||
                     prev_hash[src_rel.string()] != hash ||
                     hash.empty();
        if (needs) {
            if (!run_glslang(glslang, stage, entry, abs_src, abs_out)) return false;
            ++compiled;
        } else {
            ++skipped;
        }
        manifest.artifacts.push_back(CookedArtifact{
            .kind            = kind,
            .input_relative  = src_rel.string(),
            .input_hash      = hash,
            .output_relative = out_rel.string(),
        });
        return true;
    };

    for (const auto& p : project->pipelines) {
        auto compile_stage = [&](const project::ShaderRef& ref, const char* stage,
                                  const char* extension) -> bool {
            fs::path abs_src = project->resolve(ref.source);
            fs::path out_rel = fs::path("shaders") /
                               (p.name + "." + extension + ".spv");
            fs::path abs_out = output / out_rel;
            // Cache key includes the entry point so VS+PS sharing one .hlsl
            // get distinct invalidation when the entry changes.
            return record_and_compile(
                std::string("shader:") + extension, ref.source, abs_src,
                stage, ref.entry, abs_out, out_rel);
        };
        if (!compile_stage(p.vertex,   "vert", "vert")) return std::nullopt;
        if (!compile_stage(p.fragment, "frag", "frag")) return std::nullopt;
    }

    // Scenes: validate via load_scene then copy yaml file into cooked/scenes/.
    if (!project->startup_scene.empty()) {
        fs::path abs_src = project->resolve(project->startup_scene);
        if (!scene::load_scene(abs_src)) {
            Log::write(LogLevel::Error, kTag,
                       "scene validation failed: " + abs_src.string());
            return std::nullopt;
        }
        fs::path filename = abs_src.filename();
        fs::path out_rel = fs::path("scenes") / filename;
        fs::path abs_out = output / out_rel;
        std::error_code ec;
        fs::copy_file(abs_src, abs_out, fs::copy_options::overwrite_existing, ec);
        if (ec) {
            Log::write(LogLevel::Error, kTag,
                       "failed to copy scene: " + ec.message());
            return std::nullopt;
        }
        std::string hash = assets::ContentHash::compute_file(abs_src.string());
        manifest.artifacts.push_back(CookedArtifact{
            .kind = "scene",
            .input_relative = project->startup_scene.string(),
            .input_hash = hash,
            .output_relative = out_rel.string(),
        });
        ++scenes;
    }

    if (!manifest.save(output)) {
        Log::write(LogLevel::Error, kTag, "failed to write manifest");
        return std::nullopt;
    }

    Log::write(LogLevel::Info, kTag,
               "cooked `" + project->name + "` (" +
               std::to_string(compiled) + " compiled, " +
               std::to_string(skipped) + " skipped, " +
               std::to_string(scenes) + " scenes) → " + output.string());
    return manifest;
}

} // namespace kepler::cook
