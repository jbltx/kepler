cmake_minimum_required(VERSION 3.21)

project(Kepler
    VERSION 0.1.0
    DESCRIPTION "AI-first collaborative 3D game engine"
    LANGUAGES CXX
)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

set(CMAKE_EXPORT_COMPILE_COMMANDS ON)

# Options
option(KEPLER_BUILD_TESTS "Build unit tests" ON)
option(KEPLER_BUILD_DAEMON "Build the engine daemon" ON)
option(KEPLER_BUILD_EDITOR "Build the native editor shell (SDL3 + CEF)" ON)
option(KEPLER_BUILD_PLAYER "Build the standalone runtime player" ON)
option(KEPLER_ENABLE_CEF "Enable CEF integration in the editor shell (requires CEF binaries)" OFF)

# Dependencies via FetchContent
include(FetchContent)

FetchContent_Declare(
    flecs
    GIT_REPOSITORY https://github.com/SanderMertens/flecs.git
    GIT_TAG v4.0.4
    GIT_SHALLOW TRUE
)

FetchContent_Declare(
    glm
    GIT_REPOSITORY https://github.com/g-truc/glm.git
    GIT_TAG 1.0.1
    GIT_SHALLOW TRUE
)

FetchContent_Declare(
    yaml-cpp
    GIT_REPOSITORY https://github.com/jbeder/yaml-cpp.git
    GIT_TAG 0.8.0
    GIT_SHALLOW TRUE
)

set(YAML_CPP_BUILD_TESTS OFF CACHE BOOL "" FORCE)
set(YAML_CPP_BUILD_TOOLS OFF CACHE BOOL "" FORCE)
set(YAML_CPP_BUILD_CONTRIB OFF CACHE BOOL "" FORCE)

FetchContent_Declare(
    ixwebsocket
    GIT_REPOSITORY https://github.com/machinezone/IXWebSocket.git
    GIT_TAG v11.4.5
    GIT_SHALLOW TRUE
)
set(USE_TLS OFF CACHE BOOL "" FORCE)

FetchContent_MakeAvailable(flecs glm yaml-cpp ixwebsocket)

# SDL3 (for editor shell + player). Pulled in unconditionally so both share it.
if(KEPLER_BUILD_EDITOR OR KEPLER_BUILD_PLAYER)
    FetchContent_Declare(
        SDL3
        GIT_REPOSITORY https://github.com/libsdl-org/SDL.git
        GIT_TAG release-3.2.16
        GIT_SHALLOW TRUE
    )
    set(SDL_TEST_LIBRARY OFF CACHE BOOL "" FORCE)
    set(SDL_SHARED ON CACHE BOOL "" FORCE)
    set(SDL_STATIC OFF CACHE BOOL "" FORCE)
    FetchContent_MakeAvailable(SDL3)
endif()

# Engine modules
add_subdirectory(engine/core)
add_subdirectory(engine/ecs)
add_subdirectory(engine/render)
add_subdirectory(engine/assets)
add_subdirectory(engine/ugas)
add_subdirectory(engine/scripting)
add_subdirectory(engine/mcp)
add_subdirectory(engine/net)
add_subdirectory(engine/physics)
add_subdirectory(engine/audio)

# Daemon
if(KEPLER_BUILD_DAEMON)
    add_subdirectory(daemon)
endif()

# Native editor shell
if(KEPLER_BUILD_EDITOR)
    add_subdirectory(editor/shell)
endif()

# Standalone runtime player
if(KEPLER_BUILD_PLAYER AND EXISTS "${CMAKE_CURRENT_SOURCE_DIR}/player/CMakeLists.txt")
    add_subdirectory(player)
endif()

# Tests
if(KEPLER_BUILD_TESTS)
    enable_testing()

    FetchContent_Declare(
        googletest
        GIT_REPOSITORY https://github.com/google/googletest.git
        GIT_TAG v1.15.2
        GIT_SHALLOW TRUE
    )
    set(gtest_force_shared_crt ON CACHE BOOL "" FORCE)
    FetchContent_MakeAvailable(googletest)

    add_subdirectory(tests)
endif()
