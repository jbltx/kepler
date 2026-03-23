#pragma once

#include "kepler/core/types.hpp"

#include <string>

namespace kepler::daemon {

/// Configuration for the engine daemon process.
struct DaemonConfig {
    std::string host = "127.0.0.1";
    u16 port = 9090;
    u32 max_sessions = 32;
};

} // namespace kepler::daemon
