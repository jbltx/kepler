add_library(kepler_ugas
    src/attribute.cpp
    src/effect.cpp
    src/ability.cpp
    src/gameplay_system.cpp
    src/ugas_serializer.cpp
)

target_include_directories(kepler_ugas PUBLIC
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<INSTALL_INTERFACE:include>
)

target_link_libraries(kepler_ugas PUBLIC kepler::core kepler::ecs yaml-cpp::yaml-cpp)
target_compile_features(kepler_ugas PUBLIC cxx_std_20)

add_library(kepler::ugas ALIAS kepler_ugas)
