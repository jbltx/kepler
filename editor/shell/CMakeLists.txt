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
    src/mcp_host.cpp
    src/cef/cef_lifecycle.cpp
    src/cef/cef_app_impl.cpp
    src/cef/cef_client_impl.cpp
    src/cef/kepler_scheme.cpp
    src/cef/js_bridge.cpp
    src/cef/render_process_handler.cpp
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

# Stage the React app build output next to the editor binary so CEF can serve
# it via kepler://app/. Driven through pnpm; only runs when pnpm is on PATH.
find_program(KEPLER_PNPM pnpm)
if(KEPLER_PNPM)
    set(_kepler_web_dir "${CMAKE_SOURCE_DIR}/editor/web")
    set(_kepler_web_dist "${_kepler_web_dir}/dist")
    add_custom_command(TARGET kepler-editor POST_BUILD
        COMMAND ${KEPLER_PNPM} --dir "${_kepler_web_dir}" install --frozen-lockfile=false
        COMMAND ${KEPLER_PNPM} --dir "${_kepler_web_dir}" run build
        COMMAND ${CMAKE_COMMAND} -E copy_directory
            "${_kepler_web_dist}" "$<TARGET_FILE_DIR:kepler-editor>/web"
        COMMENT "Building editor/web and staging into $<TARGET_FILE_DIR:kepler-editor>/web"
        VERBATIM
    )
else()
    message(STATUS "pnpm not found; skipping editor/web build step. Install pnpm to enable.")
endif()
