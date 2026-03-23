#include "kepler/daemon/session_manager.hpp"
#include "kepler/core/uuid.hpp"
#include "kepler/core/log.hpp"

namespace kepler::daemon {

std::string SessionManager::create_session(const std::string& project_path) {
    std::string session_id = UUID::generate().to_string();

    auto session = std::make_unique<EditorSession>(session_id);
    if (!session->initialize(project_path)) {
        Log::write(LogLevel::Error, "SessionManager",
                   "Failed to initialize session " + session_id);
        return "";
    }

    sessions_.emplace(session_id, std::move(session));
    Log::write(LogLevel::Info, "SessionManager",
               "Created session " + session_id + " (" + std::to_string(session_count()) + " active)");
    return session_id;
}

bool SessionManager::destroy_session(const std::string& session_id) {
    auto it = sessions_.find(session_id);
    if (it == sessions_.end()) {
        return false;
    }

    it->second->shutdown();
    sessions_.erase(it);
    Log::write(LogLevel::Info, "SessionManager",
               "Destroyed session " + session_id + " (" + std::to_string(session_count()) + " active)");
    return true;
}

EditorSession* SessionManager::find_session(const std::string& session_id) {
    auto it = sessions_.find(session_id);
    return it != sessions_.end() ? it->second.get() : nullptr;
}

std::vector<std::string> SessionManager::all_session_ids() const {
    std::vector<std::string> ids;
    ids.reserve(sessions_.size());
    for (const auto& [id, _] : sessions_) {
        ids.push_back(id);
    }
    return ids;
}

u32 SessionManager::session_count() const {
    return static_cast<u32>(sessions_.size());
}

} // namespace kepler::daemon
