#pragma once

#include "kepler/daemon/native_viewport.hpp"
#include "kepler/core/engine.hpp"
#include "kepler/ecs/world.hpp"
#include "kepler/assets/asset_manager.hpp"
#include "kepler/render/scene_graph.hpp"
#include "kepler/mcp/mcp_server.hpp"

#include <memory>
#include <string>

namespace kepler::daemon {

/// An isolated engine session owned by a single editor connection.
///
/// Each EditorSession contains its own Engine, ECS World, AssetManager,
/// SceneGraph, MCPServer, and NativeViewport — fully independent of
/// other sessions.
class EditorSession {
public:
    explicit EditorSession(const std::string& id);
    ~EditorSession();

    EditorSession(const EditorSession&) = delete;
    EditorSession& operator=(const EditorSession&) = delete;

    /// Initialize engine subsystems for this session.
    bool initialize(const std::string& project_path);

    /// Shut down all subsystems.
    void shutdown();

    /// Process a JSON-RPC message through the session's MCP server.
    std::string process_message(const std::string& json_rpc_msg);

    /// Attach a native viewport as a child of the given parent window.
    bool attach_viewport(void* parent_handle, const ViewportBounds& bounds);

    /// Resize the viewport's native child window.
    void resize_viewport(const ViewportBounds& bounds);

    /// Detach and destroy the viewport's native child window.
    void detach_viewport();

    [[nodiscard]] const std::string& id() const { return id_; }
    [[nodiscard]] const std::string& project_path() const { return project_path_; }
    [[nodiscard]] bool is_initialized() const { return initialized_; }

private:
    std::string id_;
    std::string project_path_;
    bool initialized_ = false;

    Engine engine_;
    std::unique_ptr<ecs::World> world_;
    assets::AssetManager assets_;
    render::SceneGraph scene_graph_;
    mcp::MCPServer mcp_server_;
    NativeViewport viewport_;
};

} // namespace kepler::daemon
