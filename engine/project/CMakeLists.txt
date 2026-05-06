add_library(kepler_project
    src/loader.cpp
)

target_include_directories(kepler_project PUBLIC
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<INSTALL_INTERFACE:include>
)

target_link_libraries(kepler_project
    PUBLIC  kepler::core
    PRIVATE yaml-cpp::yaml-cpp
)
target_compile_features(kepler_project PUBLIC cxx_std_20)

add_library(kepler::project ALIAS kepler_project)
