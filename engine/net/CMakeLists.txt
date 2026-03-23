add_library(kepler_net
    src/messages.cpp
    src/snapshot.cpp
    src/replication.cpp
    src/prediction.cpp
    src/play_test.cpp
)

target_include_directories(kepler_net PUBLIC
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<INSTALL_INTERFACE:include>
)

target_link_libraries(kepler_net PUBLIC kepler::core)
target_compile_features(kepler_net PUBLIC cxx_std_20)

add_library(kepler::net ALIAS kepler_net)
