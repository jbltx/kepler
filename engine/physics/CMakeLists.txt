add_library(kepler_physics
    src/physics_world.cpp
    src/rigid_body.cpp
    src/collision.cpp
)

target_include_directories(kepler_physics PUBLIC
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<INSTALL_INTERFACE:include>
)

target_link_libraries(kepler_physics PUBLIC kepler::core)
target_compile_features(kepler_physics PUBLIC cxx_std_20)

add_library(kepler::physics ALIAS kepler_physics)
