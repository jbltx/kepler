# kepler-cook: build-time tool that turns a project (HLSL shaders, scene
# yaml) into a runtime-ready cooked bundle under <project>/.kepler/cooked/.

add_library(kepler_cook
    src/cook.cpp
)

target_include_directories(kepler_cook PUBLIC
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<INSTALL_INTERFACE:include>
)

target_link_libraries(kepler_cook
    PUBLIC  kepler::core kepler::project kepler::scene kepler::assets
    PRIVATE yaml-cpp::yaml-cpp
)
target_compile_features(kepler_cook PUBLIC cxx_std_20)

add_library(kepler::cook ALIAS kepler_cook)

# Standalone exe.
add_executable(kepler-cook src/main.cpp)
target_link_libraries(kepler-cook PRIVATE kepler::cook)

# Embed the glslang-standalone path at build time so anything linking the
# library (cook exe + tests) can locate it without a system PATH lookup.
# Generator expression resolves at link time. PRIVATE on the library is
# fine — only the .cpp reads the define; consumers don't need it.
if(TARGET glslang-standalone)
    add_dependencies(kepler_cook glslang-standalone)
    target_compile_definitions(kepler_cook PRIVATE
        KEPLER_GLSLANG_PATH="$<TARGET_FILE:glslang-standalone>")
else()
    message(WARNING "kepler-cook: glslang-standalone target not present; shader compile will fail at runtime")
endif()
