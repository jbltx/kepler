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
option(KEPLER_ENABLE_VULKAN "Enable real Vulkan RHI (downloads MoltenVK on macOS)" ON)
option(KEPLER_BUILD_COOK "Build the kepler-cook content pipeline tool" ON)
option(KEPLER_AUTOCOOK_PROJECTS "Cook registered projects as part of the build" ON)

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

# Vulkan stack (project-local; nothing system-wide).
#   - MoltenVK: prebuilt binary tarball on macOS, ships Vulkan headers + libMoltenVK.dylib.
#   - volk:     tiny meta-loader, FetchContent from source.
# Linux/Windows targets need a separate Vulkan-Headers fetch — TODO when we wire those.
set(KEPLER_HAS_VULKAN FALSE)
if(KEPLER_ENABLE_VULKAN)
    if(APPLE)
        FetchContent_Declare(
            moltenvk
            URL      https://github.com/KhronosGroup/MoltenVK/releases/download/v1.4.1/MoltenVK-macos.tar
            URL_HASH SHA256=5ea0c259df7ded9a275444820f09cced54d6e5a7c7a31d262de62a5cdb7e15cf
        )
        FetchContent_MakeAvailable(moltenvk)
        # FetchContent strips the outer "MoltenVK/" wrapper from the tarball;
        # actual layout under the source dir is just MoltenVK/{include,dynamic,...}.
        set(KEPLER_VULKAN_INCLUDE_DIR
            "${moltenvk_SOURCE_DIR}/MoltenVK/include"
            CACHE PATH "Vulkan headers (bundled with MoltenVK)" FORCE)
        set(KEPLER_MOLTENVK_DYLIB
            "${moltenvk_SOURCE_DIR}/MoltenVK/dynamic/dylib/macOS/libMoltenVK.dylib"
            CACHE FILEPATH "MoltenVK runtime dylib" FORCE)
        message(STATUS "MoltenVK: ${KEPLER_MOLTENVK_DYLIB}")

        FetchContent_Declare(
            volk
            GIT_REPOSITORY https://github.com/zeux/volk.git
            GIT_TAG vulkan-sdk-1.3.296.0
            GIT_SHALLOW TRUE
        )
        # Point volk's "Vulkan transitive dependency" path at MoltenVK's
        # bundled headers so it doesn't try to find a system Vulkan SDK.
        # VULKAN_HEADERS_INSTALL_DIR/include is what volk appends.
        set(VULKAN_HEADERS_INSTALL_DIR
            "${moltenvk_SOURCE_DIR}/MoltenVK"
            CACHE PATH "" FORCE)
        set(VOLK_PULL_IN_VULKAN ON  CACHE BOOL "" FORCE)
        set(VOLK_INSTALL        OFF CACHE BOOL "" FORCE)
        FetchContent_MakeAvailable(volk)

        # glslang for build-time SPIR-V compilation. We only want the
        # standalone exe; everything else is off to keep the build short.
        set(BUILD_EXTERNAL          OFF CACHE BOOL "" FORCE)
        set(ENABLE_GLSLANG_BINARIES ON  CACHE BOOL "" FORCE)
        set(ENABLE_HLSL             ON  CACHE BOOL "" FORCE)  # HLSL frontend for our shaders
        set(ENABLE_OPT              OFF CACHE BOOL "" FORCE)
        set(ENABLE_CTEST            OFF CACHE BOOL "" FORCE)
        set(GLSLANG_TESTS           OFF CACHE BOOL "" FORCE)
        set(BUILD_TESTING           OFF CACHE BOOL "" FORCE)
        FetchContent_Declare(
            glslang
            GIT_REPOSITORY https://github.com/KhronosGroup/glslang.git
            GIT_TAG vulkan-sdk-1.3.296.0
            GIT_SHALLOW TRUE
        )
        FetchContent_MakeAvailable(glslang)

        set(KEPLER_HAS_VULKAN TRUE)
    else()
        message(WARNING "KEPLER_ENABLE_VULKAN=ON only wired for macOS in this branch.")
    endif()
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
add_subdirectory(engine/project)
add_subdirectory(engine/scene)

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

# Tools (kepler-cook etc.)
if(EXISTS "${CMAKE_CURRENT_SOURCE_DIR}/tools/CMakeLists.txt")
    add_subdirectory(tools)
endif()

# Projects: registered via cmake/KeplerProject.cmake. Each subdir under
# projects/ that calls kepler_add_project() gets a cook_<name> target,
# auto-attached to kepler-player/kepler-editor when KEPLER_AUTOCOOK_PROJECTS=ON.
include(${CMAKE_CURRENT_SOURCE_DIR}/cmake/KeplerProject.cmake)
if(EXISTS "${CMAKE_CURRENT_SOURCE_DIR}/projects/CMakeLists.txt")
    add_subdirectory(projects)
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
