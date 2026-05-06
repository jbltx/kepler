# Standalone runtime player — kepler-player exe.
#
# SDL3 + engine, no editor, no CEF, no MCP. The runtime target shipped with
# games. NullRHI for now; Vulkan backend is wired in alongside the editor's.

add_library(kepler_player
    src/player_app.cpp
)

target_include_directories(kepler_player PUBLIC
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<INSTALL_INTERFACE:include>
)

target_link_libraries(kepler_player PUBLIC
    kepler::core
    kepler::ecs
    kepler::render
    kepler::assets
    kepler::ugas
    kepler::scripting
)

if(TARGET SDL3::SDL3)
    target_link_libraries(kepler_player PUBLIC SDL3::SDL3)
else()
    target_compile_definitions(kepler_player PUBLIC KEPLER_PLAYER_HEADLESS_ONLY)
endif()

target_compile_features(kepler_player PUBLIC cxx_std_20)

add_library(kepler::player ALIAS kepler_player)

add_executable(kepler-player src/main.cpp)
target_link_libraries(kepler-player PRIVATE kepler::player)

# Stage libMoltenVK.dylib next to the player binary on macOS so the runtime is
# self-contained — kepler-player picks it up via SDL_Vulkan_LoadLibrary.
if(KEPLER_HAS_VULKAN AND KEPLER_MOLTENVK_DYLIB)
    add_custom_command(TARGET kepler-player POST_BUILD
        COMMAND ${CMAKE_COMMAND} -E copy_if_different
            "${KEPLER_MOLTENVK_DYLIB}"
            "$<TARGET_FILE_DIR:kepler-player>/libMoltenVK.dylib"
        VERBATIM)
endif()

if(KEPLER_HAS_VULKAN AND KEPLER_SHADERS_DIR)
    add_dependencies(kepler-player kepler_shaders)
    add_custom_command(TARGET kepler-player POST_BUILD
        COMMAND ${CMAKE_COMMAND} -E copy_directory
            "${KEPLER_SHADERS_DIR}"
            "$<TARGET_FILE_DIR:kepler-player>/shaders"
        VERBATIM)
endif()
