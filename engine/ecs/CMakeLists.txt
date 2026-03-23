add_library(kepler_ecs
    src/world.cpp
)

target_include_directories(kepler_ecs PUBLIC
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<INSTALL_INTERFACE:include>
)

target_link_libraries(kepler_ecs PUBLIC kepler::core flecs::flecs_static)
target_compile_features(kepler_ecs PUBLIC cxx_std_20)

add_library(kepler::ecs ALIAS kepler_ecs)
