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

# Library form (linked by the exe + tests). helper_main.cpp is intentionally
# not in this list — it's compiled directly into each Helper exe target.
set(KEPLER_EDITOR_SHELL_SOURCES
    src/editor_app.cpp
    src/mcp_host.cpp
    src/ui_overlay.cpp
    src/cef/cef_lifecycle.cpp
    src/cef/cef_app_impl.cpp
    src/cef/cef_client_impl.cpp
    src/cef/kepler_scheme.cpp
    src/cef/js_bridge.cpp
    src/cef/render_handler.cpp
    src/cef/render_process_handler.cpp
)
if(APPLE AND KEPLER_HAS_CEF)
    list(APPEND KEPLER_EDITOR_SHELL_SOURCES src/cef/macos_app_shim.mm)
endif()
if(APPLE)
    list(APPEND KEPLER_EDITOR_SHELL_SOURCES src/native_view.mm)
endif()

add_library(kepler_editor_shell ${KEPLER_EDITOR_SHELL_SOURCES})

# Compile editor-internal shaders to SPIR-V at configure time and embed them
# into a generated header consumed by ui_overlay.cpp.
include(${CMAKE_SOURCE_DIR}/cmake/EmbedSpv.cmake)
kepler_embed_spv(kepler_editor_shell
    "${CMAKE_CURRENT_SOURCE_DIR}/shaders/ui_overlay.vert.glsl"
    kUiOverlayVertSpv
    "${CMAKE_CURRENT_BINARY_DIR}/ui_overlay_vert_spv.hpp")
kepler_embed_spv(kepler_editor_shell
    "${CMAKE_CURRENT_SOURCE_DIR}/shaders/ui_overlay.frag.glsl"
    kUiOverlayFragSpv
    "${CMAKE_CURRENT_BINARY_DIR}/ui_overlay_frag_spv.hpp")

target_include_directories(kepler_editor_shell PUBLIC
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<INSTALL_INTERFACE:include>
)
# So ui_overlay.cpp can #include the generated SPIR-V headers.
target_include_directories(kepler_editor_shell PRIVATE
    $<BUILD_INTERFACE:${CMAKE_CURRENT_BINARY_DIR}>
)

target_link_libraries(kepler_editor_shell PUBLIC
    kepler::core
    kepler::ecs
    kepler::render
    kepler::assets
    kepler::mcp
    kepler::ugas
    kepler::scripting
    kepler::project
    kepler::scene
)

if(TARGET SDL3::SDL3)
    target_link_libraries(kepler_editor_shell PUBLIC SDL3::SDL3)
else()
    target_compile_definitions(kepler_editor_shell PUBLIC KEPLER_EDITOR_HEADLESS_ONLY)
endif()

# Objective-C++ sources (.mm) need Cocoa.
if(APPLE)
    target_link_libraries(kepler_editor_shell PUBLIC "-framework Cocoa")
endif()

if(KEPLER_HAS_CEF)
    target_compile_definitions(kepler_editor_shell PUBLIC KEPLER_HAS_CEF=1)
    target_link_libraries(kepler_editor_shell PUBLIC libcef_dll_wrapper)
    target_include_directories(kepler_editor_shell PUBLIC ${CEF_ROOT})
endif()

target_compile_features(kepler_editor_shell PUBLIC cxx_std_20)

add_library(kepler::editor_shell ALIAS kepler_editor_shell)


# ============================================================================
# kepler-editor executable
# ============================================================================
#
# Two shapes:
#   - default (no CEF, or non-macOS): plain executable
#   - CEF on macOS:                   .app bundle + 5 Helper bundles in
#                                     Frameworks/, framework copy, post-build
#
# When CEF is added on Windows/Linux later, append branches here.

if(KEPLER_HAS_CEF AND APPLE)
    set(CEF_TARGET "kepler-editor")
    set(CEF_HELPER_TARGET "kepler-editor_Helper")
    set(CEF_HELPER_OUTPUT_NAME "kepler-editor Helper")
    SET_CEF_TARGET_OUT_DIR()
    set(CEF_APP "${CEF_TARGET_OUT_DIR}/${CEF_TARGET}.app")

    # Variables referenced in macos/Info.plist.in.
    set(EXECUTABLE_NAME "${CEF_TARGET}")
    set(PRODUCT_NAME    "${CEF_TARGET}")
    set(VERSION_SHORT   "0.1.0")

    add_executable(kepler-editor MACOSX_BUNDLE src/main.cpp)
    SET_EXECUTABLE_TARGET_PROPERTIES(kepler-editor)
    # CEF compiles with -Werror=newline-eof which trips on third-party headers
    # (Flecs in particular). Suppress on our exe targets only.
    target_compile_options(kepler-editor PRIVATE -Wno-error=newline-eof -Wno-newline-eof)
    target_link_libraries(kepler-editor PRIVATE kepler::editor_shell ${CEF_STANDARD_LIBS})
    set_target_properties(kepler-editor PROPERTIES
        MACOSX_BUNDLE_INFO_PLIST "${CMAKE_CURRENT_SOURCE_DIR}/macos/Info.plist.in"
    )

    # Copy Chromium Embedded Framework.framework into the bundle.
    COPY_MAC_FRAMEWORK("kepler-editor" "${CEF_BINARY_DIR}" "${CEF_APP}")

    # Stage libMoltenVK.dylib next to the helpers so the bundle is
    # self-contained — kepler-editor finds it via Frameworks/libMoltenVK.dylib.
    if(KEPLER_HAS_VULKAN AND KEPLER_MOLTENVK_DYLIB)
        add_custom_command(TARGET kepler-editor POST_BUILD
            COMMAND ${CMAKE_COMMAND} -E copy_if_different
                "${KEPLER_MOLTENVK_DYLIB}"
                "${CEF_APP}/Contents/Frameworks/libMoltenVK.dylib"
            VERBATIM)
    endif()

    # Stage compiled SPIR-V shaders into Resources/shaders/.

    # 5 Helper variants (main, Alerts, GPU, Plugin, Renderer).
    foreach(_suffix_list ${CEF_HELPER_APP_SUFFIXES})
        string(REPLACE ":" ";" _suffix_list ${_suffix_list})
        list(GET _suffix_list 0 _name_suffix)
        list(GET _suffix_list 1 _target_suffix)
        list(GET _suffix_list 2 _plist_suffix)

        set(_helper_target      "${CEF_HELPER_TARGET}${_target_suffix}")
        set(_helper_output_name "${CEF_HELPER_OUTPUT_NAME}${_name_suffix}")

        # Substitute helper-Info.plist manually (per cefsimple example, because
        # MACOSX_BUNDLE_INFO_PLIST's automatic substitution uses globals).
        set(_helper_info_plist "${CMAKE_CURRENT_BINARY_DIR}/helper-Info${_target_suffix}.plist")
        file(READ "${CMAKE_CURRENT_SOURCE_DIR}/macos/helper-Info.plist.in" _plist_contents)
        string(REPLACE "\${EXECUTABLE_NAME}"   "${_helper_output_name}" _plist_contents "${_plist_contents}")
        string(REPLACE "\${PRODUCT_NAME}"      "${_helper_output_name}" _plist_contents "${_plist_contents}")
        string(REPLACE "\${BUNDLE_ID_SUFFIX}"  "${_plist_suffix}"       _plist_contents "${_plist_contents}")
        string(REPLACE "\${VERSION_SHORT}"     "${VERSION_SHORT}"       _plist_contents "${_plist_contents}")
        file(WRITE "${_helper_info_plist}" "${_plist_contents}")

        add_executable(${_helper_target} MACOSX_BUNDLE
            src/cef/helper_main.cpp
            src/cef/render_process_handler.cpp
        )
        SET_EXECUTABLE_TARGET_PROPERTIES(${_helper_target})
        target_compile_options(${_helper_target} PRIVATE -Wno-error=newline-eof -Wno-newline-eof)
        target_compile_definitions(${_helper_target} PRIVATE KEPLER_HAS_CEF=1)
        target_include_directories(${_helper_target} PRIVATE
            ${CMAKE_CURRENT_SOURCE_DIR}/include
            ${CEF_ROOT}
        )
        target_link_libraries(${_helper_target} PRIVATE
            kepler::core
            libcef_dll_wrapper
            ${CEF_STANDARD_LIBS}
        )
        set_target_properties(${_helper_target} PROPERTIES
            MACOSX_BUNDLE_INFO_PLIST "${_helper_info_plist}"
            OUTPUT_NAME              "${_helper_output_name}"
        )

        add_dependencies(kepler-editor "${_helper_target}")

        add_custom_command(TARGET kepler-editor POST_BUILD
            COMMAND ${CMAKE_COMMAND} -E copy_directory
                "${CEF_TARGET_OUT_DIR}/${_helper_output_name}.app"
                "${CEF_APP}/Contents/Frameworks/${_helper_output_name}.app"
            VERBATIM
        )
    endforeach()

    # Stage editor/web/dist into the bundle's Resources/web/ so CEF can serve
    # it via kepler://app/. Driven through pnpm.
    find_program(KEPLER_PNPM pnpm)
    if(KEPLER_PNPM)
        set(_kepler_web_dir  "${CMAKE_SOURCE_DIR}/editor/web")
        add_custom_command(TARGET kepler-editor POST_BUILD
            COMMAND ${KEPLER_PNPM} --dir "${_kepler_web_dir}" install --frozen-lockfile=false
            COMMAND ${KEPLER_PNPM} --dir "${_kepler_web_dir}" run build
            COMMAND ${CMAKE_COMMAND} -E copy_directory
                "${_kepler_web_dir}/dist" "${CEF_APP}/Contents/Resources/web"
            COMMENT "Building editor/web → ${CEF_APP}/Contents/Resources/web"
            VERBATIM
        )
    endif()

else()
    # Non-bundle path (default; pre-CEF; non-macOS).
    add_executable(kepler-editor src/main.cpp)
    target_link_libraries(kepler-editor PRIVATE kepler::editor_shell)

    # CEF runtime layout (Linux/Windows when CEF is enabled).
    if(KEPLER_HAS_CEF)
        add_custom_command(TARGET kepler-editor POST_BUILD
            COMMAND ${CMAKE_COMMAND} -E copy_directory
                "${CEF_ROOT}/Resources" "$<TARGET_FILE_DIR:kepler-editor>"
            COMMAND ${CMAKE_COMMAND} -E copy_directory
                "${CEF_ROOT}/Release" "$<TARGET_FILE_DIR:kepler-editor>"
        )
    endif()

    # Stage libMoltenVK.dylib next to the binary on macOS.
    if(KEPLER_HAS_VULKAN AND KEPLER_MOLTENVK_DYLIB)
        add_custom_command(TARGET kepler-editor POST_BUILD
            COMMAND ${CMAKE_COMMAND} -E copy_if_different
                "${KEPLER_MOLTENVK_DYLIB}"
                "$<TARGET_FILE_DIR:kepler-editor>/libMoltenVK.dylib"
            VERBATIM)
    endif()


    # Stage editor/web/dist next to the binary for the kepler:// scheme.
    find_program(KEPLER_PNPM pnpm)
    if(KEPLER_PNPM)
        set(_kepler_web_dir "${CMAKE_SOURCE_DIR}/editor/web")
        add_custom_command(TARGET kepler-editor POST_BUILD
            COMMAND ${KEPLER_PNPM} --dir "${_kepler_web_dir}" install --frozen-lockfile=false
            COMMAND ${KEPLER_PNPM} --dir "${_kepler_web_dir}" run build
            COMMAND ${CMAKE_COMMAND} -E copy_directory
                "${_kepler_web_dir}/dist" "$<TARGET_FILE_DIR:kepler-editor>/web"
            COMMENT "Building editor/web → $<TARGET_FILE_DIR:kepler-editor>/web"
            VERBATIM
        )
    else()
        message(STATUS "pnpm not found; skipping editor/web build step.")
    endif()
endif()
