add_library(kepler_render
    src/rhi.cpp
    src/dx12_rhi.cpp
    src/vulkan_rhi.cpp
    src/shader_compiler.cpp
    src/render_graph.cpp
    src/scene_graph.cpp
    src/pipeline_registry.cpp
    src/scene_renderer.cpp
)

target_include_directories(kepler_render PUBLIC
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<INSTALL_INTERFACE:include>
)

target_link_libraries(kepler_render PUBLIC kepler::core kepler::ecs)
target_compile_features(kepler_render PUBLIC cxx_std_20)

if(KEPLER_HAS_VULKAN)
    target_link_libraries(kepler_render PUBLIC volk)
    target_compile_definitions(kepler_render PUBLIC KEPLER_HAS_VULKAN=1)
endif()

# Engine no longer compiles shaders. HLSL → SPIR-V is now per-project work
# done by tools/cook (kepler-cook). glslang is FetchContent'd from the root
# CMakeLists and consumed only by tools/cook.

add_library(kepler::render ALIAS kepler_render)
