#include "kepler/assets/hot_reload.hpp"

namespace kepler::assets {

// --- FileWatcher ---

bool FileWatcher::watch(const std::filesystem::path& directory) {
    std::string dir_str = directory.string();
    if (watched_.count(dir_str)) return false;
    watched_.insert(dir_str);
    Log::write(LogLevel::Info, "HotReload", "Watching directory: " + dir_str);
    return true;
}

bool FileWatcher::unwatch(const std::filesystem::path& directory) {
    std::string dir_str = directory.string();
    auto it = watched_.find(dir_str);
    if (it == watched_.end()) return false;
    watched_.erase(it);
    Log::write(LogLevel::Info, "HotReload", "Stopped watching: " + dir_str);
    return true;
}

std::vector<FileChangeEvent> FileWatcher::poll() {
    auto changes = std::move(pending_changes_);
    pending_changes_.clear();

    // Notify callbacks
    for (const auto& event : changes) {
        for (const auto& cb : callbacks_) {
            cb(event);
        }
    }

    return changes;
}

void FileWatcher::on_change(FileChangeCallback callback) {
    callbacks_.push_back(std::move(callback));
}

void FileWatcher::inject_change(const FileChangeEvent& event) {
    pending_changes_.push_back(event);
}

bool FileWatcher::is_watching(const std::filesystem::path& directory) const {
    return watched_.count(directory.string()) > 0;
}

// --- HotReloadManager ---

bool HotReloadManager::start(const std::filesystem::path& project_root) {
    if (running_) return false;
    project_root_ = project_root;
    running_ = true;
    Log::write(LogLevel::Info, "HotReload", "Hot-reload started for: " + project_root.string());
    return true;
}

void HotReloadManager::stop() {
    if (!running_) return;
    running_ = false;
    Log::write(LogLevel::Info, "HotReload", "Hot-reload stopped");
}

u32 HotReloadManager::poll_and_reload() {
    if (!running_) return 0;

    auto changes = watcher_.poll();
    u32 reloaded = 0;

    for (const auto& event : changes) {
        Log::write(LogLevel::Info, "HotReload",
            "Asset changed: " + event.path.string() +
            " (" + (event.type == FileChangeType::Created ? "created" :
                     event.type == FileChangeType::Modified ? "modified" : "deleted") + ")");
        ++reloaded;
    }

    reload_count_ += reloaded;
    return reloaded;
}

} // namespace kepler::assets
