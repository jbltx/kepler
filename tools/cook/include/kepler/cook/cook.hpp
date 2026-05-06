#pragma once

#include <filesystem>
#include <optional>
#include <string>
#include <vector>

namespace kepler::cook {

struct CookOptions {
    std::filesystem::path project_root;          ///< Directory containing kepler.yaml
    std::filesystem::path output_dir;            ///< Default: <project_root>/.kepler/cooked
    std::filesystem::path glslang_executable;    ///< Default: KEPLER_GLSLANG_PATH compile-time const
    bool force = false;                          ///< Re-cook even if hashes match
};

/// Per-input record in the manifest.
struct CookedArtifact {
    std::string kind;            ///< "shader" | "scene"
    std::string input_relative;  ///< project-relative source path
    std::string input_hash;      ///< FNV-1a 64 hex of source file
    std::string output_relative; ///< output-relative target path
};

struct CookManifest {
    std::string project_name;
    std::string cooked_at;       ///< ISO 8601 UTC string
    std::vector<CookedArtifact> artifacts;

    /// Read a previously written manifest. Returns nullopt if missing/malformed.
    static std::optional<CookManifest> load(const std::filesystem::path& dir);

    /// Persist as <dir>/manifest.yaml.
    bool save(const std::filesystem::path& dir) const;
};

/// Cook a project. Returns the new manifest on success, nullopt on error.
[[nodiscard]] std::optional<CookManifest> cook(const CookOptions& options);

} // namespace kepler::cook
