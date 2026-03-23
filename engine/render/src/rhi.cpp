#include "kepler/render/rhi.hpp"
#include "kepler/core/log.hpp"

namespace kepler::render {

bool NullRHI::initialize(const RHIConfig& /*config*/) {
    Log::write(LogLevel::Info, "Render", "NullRHI initialized (headless mode)");
    return true;
}

void NullRHI::shutdown() {
    Log::write(LogLevel::Info, "Render", "NullRHI shut down");
}

} // namespace kepler::render
