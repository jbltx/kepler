#pragma once

#include "kepler/daemon/session.hpp"
#include "kepler/core/types.hpp"

#include <memory>
#include <string>
#include <unordered_map>
#include <vector>

namespace kepler::daemon {

/// Manages the lifecycle of editor sessions.
class SessionManager {
public:
    /// Create a new session for the given project path. Returns the session ID.
    std::string create_session(const std::string& project_path);

    /// Destroy a session by ID. Returns false if not found.
    bool destroy_session(const std::string& session_id);

    /// Look up a session by ID. Returns nullptr if not found.
    [[nodiscard]] EditorSession* find_session(const std::string& session_id);

    /// Get all active session IDs.
    [[nodiscard]] std::vector<std::string> all_session_ids() const;

    /// Number of active sessions.
    [[nodiscard]] u32 session_count() const;

private:
    std::unordered_map<std::string, std::unique_ptr<EditorSession>> sessions_;
};

} // namespace kepler::daemon
