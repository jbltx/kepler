#pragma once

#include "kepler/core/types.hpp"
#include "kepler/core/uuid.hpp"
#include "kepler/core/log.hpp"

#include <functional>
#include <optional>
#include <string>
#include <unordered_map>
#include <unordered_set>
#include <vector>
#include <filesystem>

namespace kepler::assets {

/// Event types for hot-reload notifications.
enum class FileChangeType : u8 {
    Created,
    Modified,
    Deleted
};

/// Describes a file change event.
struct FileChangeEvent {
    std::filesystem::path path;
    FileChangeType type;
    u64 timestamp = 0;
};

/// Callback invoked when a file change is detected.
using FileChangeCallback = std::function<void(const FileChangeEvent&)>;

/// File watcher stub — monitors directories for asset changes.
/// In production, this would use platform-specific APIs (inotify, FSEvents, ReadDirectoryChanges).
class FileWatcher {
public:
    /// Start watching a directory path.
    bool watch(const std::filesystem::path& directory);

    /// Stop watching a directory path.
    bool unwatch(const std::filesystem::path& directory);

    /// Poll for pending changes (stub returns manually injected changes).
    std::vector<FileChangeEvent> poll();

    /// Register a callback for file change events.
    void on_change(FileChangeCallback callback);

    /// Inject a change event for testing purposes.
    void inject_change(const FileChangeEvent& event);

    /// Get the number of watched directories.
    [[nodiscard]] std::size_t watched_count() const { return watched_.size(); }

    /// Check if a directory is being watched.
    [[nodiscard]] bool is_watching(const std::filesystem::path& directory) const;

private:
    std::unordered_set<std::string> watched_;
    std::vector<FileChangeCallback> callbacks_;
    std::vector<FileChangeEvent> pending_changes_;
};

/// Hot-reload coordinator — watches for asset changes and triggers reload.
class HotReloadManager {
public:
    /// Start the hot-reload system for a project directory.
    bool start(const std::filesystem::path& project_root);

    /// Stop the hot-reload system.
    void stop();

    /// Poll for changes and process them.
    /// Returns the number of assets reloaded.
    u32 poll_and_reload();

    /// Get the total number of reloads performed.
    [[nodiscard]] u32 reload_count() const { return reload_count_; }

    [[nodiscard]] bool is_running() const { return running_; }

    /// Get the file watcher for direct access.
    FileWatcher& watcher() { return watcher_; }

private:
    FileWatcher watcher_;
    bool running_ = false;
    u32 reload_count_ = 0;
    std::filesystem::path project_root_;
};

} // namespace kepler::assets
