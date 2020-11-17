#pragma once

#include <KeplerEngine/Core/Logger.h>

namespace KeplerEngine {

    class KEPLER_ENGINE_EXPORT FileSystem
    {
    public:
        
#ifdef _WIN32
        static constexpr char g_separator = '\\';
        static constexpr char g_foreignSeparator = '/';
#else 
        static constexpr char g_separator = '/';
        static constexpr char g_foreignSeparator = '\\';
#endif
        static std::string dirname(const std::string &path) 
        {

            size_t len = path.size();
            size_t idx = path.find_last_of(g_separator);
            if (idx == std::string::npos) {
                return std::string() + g_separator;
            }
            return path.substr(0, idx);
        }

        static std::string combine(const std::vector<std::string> &paths) {
            assert(paths.size() > 0);
            std::string ret = paths[0];
            for (int i = 1; i < paths.size(); i++) {
                if (ret.find_last_of(g_separator) != ret.size() - 1) {
                    ret += g_separator;
                }
                ret += paths[i];
            }
            return ret;
        }

        static std::string resolve(const std::string &iPath)
        {
            std::string path = iPath;

            for (int i = 0; i < path.size(); i++)
            {
                if (path[i] == g_foreignSeparator)
                    path[i] = g_separator;
            }

            // Split path into parts
            std::vector<std::string> parts;
            std::stringstream ss(path);

            std::string name;
            while (std::getline(ss, name, g_separator))
            {
                parts.push_back(name);
            }

            // Process sub-paths, handling '.' and '..'
            std::vector<std::string> stack;
            size_t removableItems = 0;
            bool absolute = false;

            size_t numParts = parts.size();
            for (size_t i = 0; i < numParts; i++)
            {
                // Get sub-path
                const std::string & path = parts[i];

                // Check if it is the beginning of an absolute path
                if (i == 0 && (path.empty() || (path.length() == 2 && path[1] == ':'))) {
                    absolute = true;
                }

                // Ignore '.'
                if (path == ".") {
                    continue;
                }

                // Handle '..'
                else if (path == ".." && removableItems > 0)
                {
                    stack.pop_back();
                    removableItems--;
                }

                // Regular sub-path
                else
                {
                    // Add to stack
                    stack.push_back(path);

                    // Check if sub-path is removable by '..' entries
                    if (!(i == 0 && absolute) && path != "..")
                    {
                        removableItems++;
                    }
                }
            }

            // Compose resolved string
            std::string resolved = "";

            for (size_t i = 0; i < stack.size(); i++)
            {
                // Add sub-string
                resolved += stack[i];

                // Add separator, except for the last item (unless it is also the beginning of an absolute path)
                if (i + 1 < stack.size() || (i == 0 && absolute))
                    resolved += g_separator;
            }

            // Return resolved path
            if (resolved.empty()) return ".";
            else                  return resolved;
        }
        
    };
}
