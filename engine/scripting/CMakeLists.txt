add_library(kepler_scripting
    src/node_graph.cpp
    src/node_types.cpp
    src/compiler.cpp
    src/vm.cpp
)

target_include_directories(kepler_scripting PUBLIC
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<INSTALL_INTERFACE:include>
)

target_link_libraries(kepler_scripting PUBLIC kepler::core)
target_compile_features(kepler_scripting PUBLIC cxx_std_20)

add_library(kepler::scripting ALIAS kepler_scripting)
