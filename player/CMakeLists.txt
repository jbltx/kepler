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
