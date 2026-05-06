#pragma once

#include "kepler/scene/scene_def.hpp"

#include <filesystem>
#include <optional>

namespace kepler::scene {

/// Load a `.scene.yaml` from disk. Returns nullopt on missing/malformed
/// input; an error string is logged via kepler::Log.
[[nodiscard]] std::optional<SceneDef> load_scene(const std::filesystem::path& path);

} // namespace kepler::scene
