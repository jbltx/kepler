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

    # Compile HLSL → SPIR-V at build time using glslang's HLSL frontend.
    #   -D       parse the input as HLSL (otherwise glslang assumes GLSL)
    #   -V       output SPIR-V for Vulkan (1.0 by default)
    #   -S X     shader stage (vert/frag/comp)
    #   -e X     entry point function (VSMain / PSMain by convention)
    # The same .hlsl file is compiled twice with different stages + entries.
    set(_shaders_src "${CMAKE_CURRENT_SOURCE_DIR}/shaders")
    set(_shaders_dst "${CMAKE_CURRENT_BINARY_DIR}/shaders")
    file(MAKE_DIRECTORY "${_shaders_dst}")

    function(kepler_compile_hlsl SRC ENTRY STAGE OUTNAME)
        set(_out "${_shaders_dst}/${OUTNAME}")
        add_custom_command(
            OUTPUT  "${_out}"
            COMMAND $<TARGET_FILE:glslang-standalone>
                    -D -V -S ${STAGE} -e ${ENTRY}
                    "${_shaders_src}/${SRC}" -o "${_out}"
            DEPENDS "${_shaders_src}/${SRC}" glslang-standalone
            COMMENT "HLSL→SPV ${SRC}:${ENTRY} (${STAGE}) → ${OUTNAME}"
            VERBATIM)
        list(APPEND KEPLER_SPIRV_OUTPUTS "${_out}")
        set(KEPLER_SPIRV_OUTPUTS "${KEPLER_SPIRV_OUTPUTS}" PARENT_SCOPE)
    endfunction()

    kepler_compile_hlsl(triangle.hlsl VSMain vert triangle.vert.spv)
    kepler_compile_hlsl(triangle.hlsl PSMain frag triangle.frag.spv)

    add_custom_target(kepler_shaders DEPENDS ${KEPLER_SPIRV_OUTPUTS})
    add_dependencies(kepler_render kepler_shaders)

    # Expose the staged shader directory so editor/player can copy it into
    # their bundles at POST_BUILD.
    set(KEPLER_SHADERS_DIR "${_shaders_dst}"
        CACHE PATH "Compiled SPIR-V shader directory" FORCE)
endif()

add_library(kepler::render ALIAS kepler_render)
