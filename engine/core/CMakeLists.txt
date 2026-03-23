add_library(kepler_core
    src/engine.cpp
    src/log.cpp
    src/memory.cpp
    src/uuid.cpp
)

target_include_directories(kepler_core PUBLIC
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<INSTALL_INTERFACE:include>
)

target_link_libraries(kepler_core PUBLIC glm::glm)
target_compile_features(kepler_core PUBLIC cxx_std_20)

add_library(kepler::core ALIAS kepler_core)
