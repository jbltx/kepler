add_library(kepler_render
    src/rhi.cpp
    src/dx12_rhi.cpp
    src/vulkan_rhi.cpp
    src/shader_compiler.cpp
    src/render_graph.cpp
    src/scene_graph.cpp
)

target_include_directories(kepler_render PUBLIC
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<INSTALL_INTERFACE:include>
)

target_link_libraries(kepler_render PUBLIC kepler::core)
target_compile_features(kepler_render PUBLIC cxx_std_20)

if(KEPLER_HAS_VULKAN)
    target_link_libraries(kepler_render PUBLIC volk)
    target_compile_definitions(kepler_render PUBLIC KEPLER_HAS_VULKAN=1)
endif()

add_library(kepler::render ALIAS kepler_render)
