#pragma once

#include "kepler/daemon/session_manager.hpp"

#include <string>

namespace kepler::daemon {

/// Routes incoming JSON-RPC messages to the appropriate handler.
///
/// Session lifecycle methods (session.open, session.close, session.list) and
/// viewport methods (viewport.attach, viewport.resize, viewport.detach) are
/// handled directly. All other methods are forwarded to the target session's
/// MCPServer after extracting session_id from params.
class MessageDispatcher {
public:
    explicit MessageDispatcher(SessionManager& session_manager);

    /// Process a raw JSON-RPC message string and return the response string.
    std::string dispatch(const std::string& message);

private:
    SessionManager& session_manager_;

    std::string handle_session_open(const std::string& id_json, const std::string& project_path);
    std::string handle_session_close(const std::string& id_json, const std::string& session_id);
    std::string handle_session_list(const std::string& id_json);
    std::string handle_viewport_attach(const std::string& id_json, const std::string& session_id,
                                       void* parent_handle, const ViewportBounds& bounds);
    std::string handle_viewport_resize(const std::string& id_json, const std::string& session_id,
                                       const ViewportBounds& bounds);
    std::string handle_viewport_detach(const std::string& id_json, const std::string& session_id);

    std::string make_success(const std::string& id_json, const std::string& result_json);
    std::string make_error(const std::string& id_json, int code, const std::string& message);
};

} // namespace kepler::daemon
