#include "kepler/daemon/session.hpp"
#include "kepler/core/log.hpp"

namespace kepler::daemon {

EditorSession::EditorSession(const std::string& id)
    : id_(id) {}

EditorSession::~EditorSession() {
    if (initialized_) {
        shutdown();
    }
}

bool EditorSession::initialize(const std::string& project_path) {
    if (initialized_) {
        Log::write(LogLevel::Warn, "EditorSession", "Session " + id_ + " already initialized");
        return false;
    }

    project_path_ = project_path;

    // Initialize the engine in headless mode.
    EngineConfig engine_config;
    engine_config.project_name = "session-" + id_;
    engine_config.headless = true;

    if (!engine_.initialize(engine_config)) {
        Log::write(LogLevel::Error, "EditorSession", "Failed to initialize engine for session " + id_);
        return false;
    }

    // Create the ECS world.
    world_ = std::make_unique<ecs::World>();

    // Initialize the MCP server (registers built-in engine tools).
    mcp::MCPServerConfig mcp_config;
    if (!mcp_server_.initialize(mcp_config)) {
        Log::write(LogLevel::Error, "EditorSession", "Failed to initialize MCP server for session " + id_);
        engine_.shutdown();
        return false;
    }

    initialized_ = true;
    Log::write(LogLevel::Info, "EditorSession",
               "Session " + id_ + " initialized (project: " + project_path_ + ")");
    return true;
}

void EditorSession::shutdown() {
    if (!initialized_) {
        return;
    }

    detach_viewport();
    mcp_server_.shutdown();
    world_.reset();
    engine_.shutdown();

    initialized_ = false;
    Log::write(LogLevel::Info, "EditorSession", "Session " + id_ + " shut down");
}

std::string EditorSession::process_message(const std::string& json_rpc_msg) {
    return mcp_server_.process_message(json_rpc_msg);
}

bool EditorSession::attach_viewport(void* parent_handle, const ViewportBounds& bounds) {
    return viewport_.attach(parent_handle, bounds);
}

void EditorSession::resize_viewport(const ViewportBounds& bounds) {
    viewport_.resize(bounds);
}

void EditorSession::detach_viewport() {
    viewport_.detach();
}

} // namespace kepler::daemon
