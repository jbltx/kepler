#pragma once

#include "kepler/project/project.hpp"

#include <filesystem>
#include <optional>

namespace kepler::project {

/// Load a `kepler.yaml` from disk. `path` may be either the directory containing
/// `kepler.yaml` or the file itself. Returns std::nullopt on missing/malformed
/// input; an error string is logged via kepler::Log.
[[nodiscard]] std::optional<Project> load_project(const std::filesystem::path& path);

} // namespace kepler::project
