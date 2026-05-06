add_library(kepler_daemon
    src/session.cpp
    src/session_manager.cpp
    src/message_dispatcher.cpp
    src/websocket_server.cpp
    src/daemon.cpp
)

target_include_directories(kepler_daemon PUBLIC
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<INSTALL_INTERFACE:include>
)

target_link_libraries(kepler_daemon PUBLIC
    kepler::core
    kepler::ecs
    kepler::assets
    kepler::render
    kepler::mcp
    ixwebsocket::ixwebsocket
)

target_compile_features(kepler_daemon PUBLIC cxx_std_20)

add_library(kepler::daemon ALIAS kepler_daemon)

# Standalone daemon executable.
add_executable(kepler-daemon src/main.cpp)
target_link_libraries(kepler-daemon PRIVATE kepler::daemon)
