# Locate a Chromium Embedded Framework binary distribution.
#
# Set KEPLER_CEF_DIR to point at an unpacked CEF distribution (the directory
# that contains cmake/cef_variables.cmake, libcef_dll/, Resources/, Release/
# and Debug/). When found, this module includes CEF's own cmake helpers and
# defines KEPLER_HAS_CEF=1; otherwise the editor shell falls back to its
# non-CEF code path (Phase 1 behaviour).
#
# Spotify Automated CEF Builds:
#   https://cef-builds.spotifycdn.com/index.html
#
# Pin a known version per platform; recommended baseline as of late 2025:
#   CEF 131.3.5+gfdc7504+chromium-131.0.6778.205
#
# To enable CEF integration:
#   1. Download the CEF binary distribution for your platform (Spotify CDN).
#   2. Untar it to e.g. ~/cef_binary_131.3.5_macosarm64
#   3. Configure with -DKEPLER_ENABLE_CEF=ON -DKEPLER_CEF_DIR=<that path>

set(KEPLER_HAS_CEF 0 CACHE INTERNAL "True when a CEF distribution was located")

if(NOT KEPLER_ENABLE_CEF)
    return()
endif()

if(NOT KEPLER_CEF_DIR)
    message(STATUS "CEF: KEPLER_ENABLE_CEF=ON but KEPLER_CEF_DIR is unset; skipping CEF integration")
    return()
endif()

if(NOT EXISTS "${KEPLER_CEF_DIR}/cmake/cef_variables.cmake")
    message(WARNING "CEF: KEPLER_CEF_DIR does not look like a CEF distribution: ${KEPLER_CEF_DIR}")
    return()
endif()

set(CEF_ROOT "${KEPLER_CEF_DIR}" CACHE PATH "Path to the CEF binary distribution")
list(APPEND CMAKE_MODULE_PATH "${CEF_ROOT}/cmake")

# Pulls in CEF macros: SET_EXECUTABLE_TARGET_PROPERTIES, ADD_LOGICAL_TARGET,
# ADD_MAC_HELPER_APP_TARGET, FIND_LINUX_LIBRARIES etc.
find_package(CEF REQUIRED)

# CEF's wrapper static lib (libcef_dll_wrapper) is built from source.
add_subdirectory("${CEF_ROOT}/libcef_dll" "${CMAKE_BINARY_DIR}/libcef_dll_wrapper")

set(KEPLER_HAS_CEF 1 CACHE INTERNAL "True when a CEF distribution was located" FORCE)
message(STATUS "CEF: located distribution at ${CEF_ROOT}")
