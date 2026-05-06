add_library(kepler_scene
    src/loader.cpp
    src/instantiate.cpp
)

target_include_directories(kepler_scene PUBLIC
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<INSTALL_INTERFACE:include>
)

target_link_libraries(kepler_scene
    PUBLIC  kepler::core kepler::ecs
    PRIVATE yaml-cpp::yaml-cpp
)
target_compile_features(kepler_scene PUBLIC cxx_std_20)

add_library(kepler::scene ALIAS kepler_scene)
