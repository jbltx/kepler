# Native editor shell — kepler-editor exe.
#
# Phase 1: SDL3 + in-process engine, NullRHI.
# Phase 2: CEF integration (windowed mode) — opt-in via -DKEPLER_ENABLE_CEF=ON
#          + -DKEPLER_CEF_DIR=<path to a Spotify CEF binary distribution>.
#
# When CEF is not enabled, the cef_* sources still compile but collapse to
# no-ops (guarded by KEPLER_HAS_CEF), so the build stays green everywhere.

list(APPEND CMAKE_MODULE_PATH "${CMAKE_CURRENT_SOURCE_DIR}/cmake")
include(find_cef)

set(KEPLER_EDITOR_SHELL_SOURCES
    src/editor_app.cpp
    src/cef/cef_lifecycle.cpp
    src/cef/cef_app_impl.cpp
    src/cef/cef_client_impl.cpp
)

add_library(kepler_editor_shell ${KEPLER_EDITOR_SHELL_SOURCES})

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

if(TARGET SDL3::SDL3)
    target_link_libraries(kepler_editor_shell PUBLIC SDL3::SDL3)
else()
    target_compile_definitions(kepler_editor_shell PUBLIC KEPLER_EDITOR_HEADLESS_ONLY)
endif()

if(KEPLER_HAS_CEF)
    target_compile_definitions(kepler_editor_shell PUBLIC KEPLER_HAS_CEF=1)
    target_link_libraries(kepler_editor_shell PUBLIC libcef_dll_wrapper)
    target_include_directories(kepler_editor_shell PUBLIC ${CEF_ROOT})
endif()

target_compile_features(kepler_editor_shell PUBLIC cxx_std_20)

add_library(kepler::editor_shell ALIAS kepler_editor_shell)

# Standalone executable.
add_executable(kepler-editor src/main.cpp)
target_link_libraries(kepler-editor PRIVATE kepler::editor_shell)

# CEF runtime layout (only when CEF is enabled).
if(KEPLER_HAS_CEF)
    if(APPLE)
        # macOS requires a .app bundle plus 4 Helper variants inside Frameworks/.
        # CEF ships ADD_MAC_HELPER_APP_TARGET to template these correctly; full
        # bundle wiring is left as a TODO for the platform-packaging pass.
        message(STATUS "CEF: macOS .app bundle + Helper apps wiring is a follow-up task")
    elseif(WIN32 OR UNIX)
        # Stage CEF Release/Resources beside the exe.
        add_custom_command(TARGET kepler-editor POST_BUILD
            COMMAND ${CMAKE_COMMAND} -E copy_directory
                "${CEF_ROOT}/Resources" "$<TARGET_FILE_DIR:kepler-editor>"
            COMMAND ${CMAKE_COMMAND} -E copy_directory
                "${CEF_ROOT}/Release" "$<TARGET_FILE_DIR:kepler-editor>"
        )
    endif()
endif()
