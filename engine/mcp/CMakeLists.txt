add_library(kepler_mcp
    src/json_rpc.cpp
    src/command_router.cpp
    src/mcp_server.cpp
    src/agent_loop.cpp
)

target_include_directories(kepler_mcp PUBLIC
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<INSTALL_INTERFACE:include>
)

target_link_libraries(kepler_mcp PUBLIC kepler::core)
target_compile_features(kepler_mcp PUBLIC cxx_std_20)

add_library(kepler::mcp ALIAS kepler_mcp)
