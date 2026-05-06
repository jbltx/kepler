# Native editor shell — kepler-editor exe.
#
# Phase 1: SDL3 + in-process engine, no CEF yet. Vulkan stubbed via NullRHI.
# CEF integration arrives in Phase 2.

# The library form is exposed so unit tests can link EditorApp directly.
# Tests build with KEPLER_EDITOR_HEADLESS_ONLY to avoid linking SDL.
add_library(kepler_editor_shell
    src/editor_app.cpp
)

target_include_directories(kepler_editor_shell PUBLIC
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<INSTALL_INTERFACE:include>
)

target_link_libraries(kepler_editor_shell PUBLIC
    kepler::core
    kepler::ecs
    kepler::render
    kepler::assets
    kepler::mcp
    kepler::ugas
    kepler::scripting
)

# When SDL3 is available, link it and define the windowed code path.
if(TARGET SDL3::SDL3)
    target_link_libraries(kepler_editor_shell PUBLIC SDL3::SDL3)
else()
    target_compile_definitions(kepler_editor_shell PUBLIC KEPLER_EDITOR_HEADLESS_ONLY)
endif()

target_compile_features(kepler_editor_shell PUBLIC cxx_std_20)

add_library(kepler::editor_shell ALIAS kepler_editor_shell)

# Standalone executable.
add_executable(kepler-editor src/main.cpp)
target_link_libraries(kepler-editor PRIVATE kepler::editor_shell)
