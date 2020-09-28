# -----------------------------------------------------------------------------
# CMake Related
# -----------------------------------------------------------------------------
cmake_minimum_required(VERSION 3.15)
list(APPEND CMAKE_MODULE_PATH "${CMAKE_CURRENT_LIST_DIR}/cmake")
include(JSONParser)
include(GNUInstallDirs)

# -----------------------------------------------------------------------------
# Project Description (Engine)
# -----------------------------------------------------------------------------
project(Kepler 
    VERSION 2020.1.1
    DESCRIPTION "Vulkan based rendering engine"
    HOMEPAGE_URL "https://github.com/jbltx/kepler"
    LANGUAGES CXX)
add_compile_definitions($<$<CONFIG:Debug>:KEPLER_DEBUG>)

# -----------------------------------------------------------------------------
# Requirements
# -----------------------------------------------------------------------------
set(CMAKE_CXX_STANDARD 17)
find_package(Vulkan REQUIRED)
find_package(SDL2 REQUIRED)
if(APPLE)
    find_library(MoltenVK_LIBRARY 
        MoltenVK 
        PATHS "$ENV{VULKAN_SDK}/lib"
    )
    mark_as_advanced(MoltenVK_LIBRARY)
    set(Vulkan_ICD_FILES "${CMAKE_SOURCE_DIR}/resources/vulkan/icd.d/MoltenVK_icd.json")
endif()


# -----------------------------------------------------------------------------
# Kepler Engine
# -----------------------------------------------------------------------------
set(KeplerEngine_DIR "${CMAKE_CURRENT_SOURCE_DIR}/src/KeplerEngine")
file(GLOB_RECURSE KEPLER_ENGINE_CPP_FILES 
    "${KeplerEngine_DIR}/*.cpp")
file(GLOB_RECURSE KEPLER_ENGINE_H_FILES 
    "${KeplerEngine_DIR}/*.h")
file(GLOB_RECURSE KEPLER_ENGINE_INCLUDE_FILES 
    "${CMAKE_CURRENT_SOURCE_DIR}/include/KeplerEngine/*.h")
source_group("Private Headers" FILES ${KEPLER_ENGINE_H_FILES})
source_group("Public Headers" FILES ${KEPLER_ENGINE_INCLUDE_FILES})

add_library(Engine SHARED
    ${KEPLER_ENGINE_CPP_FILES}
    ${KEPLER_ENGINE_INCLUDE_FILES}
    ${KEPLER_ENGINE_H_FILES})
target_include_directories(Engine 
    PUBLIC
        $<INSTALL_INTERFACE:include>    
        $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    PRIVATE
        ${KeplerEngine_DIR}
)
install(TARGETS Engine
    EXPORT kepler-targets
    LIBRARY DESTINATION ${CMAKE_INSTALL_LIBDIR}
    ARCHIVE DESTINATION ${CMAKE_INSTALL_LIBDIR}
    PUBLIC_HEADER DESTINATION ${CMAKE_INSTALL_INCLUDEDIR}
)
install(DIRECTORY 
    "${CMAKE_CURRENT_SOURCE_DIR}/include/"
    DESTINATION "${CMAKE_INSTALL_INCLUDEDIR}")
install(EXPORT kepler-targets
  FILE
    KeplerTargets.cmake
  NAMESPACE
    Kepler::
  DESTINATION
    ${CMAKE_INSTALL_LIBDIR}/cmake/Kepler
)
install(FILES 
    "${CMAKE_CURRENT_SOURCE_DIR}/cmake/KeplerConfig.cmake"
    DESTINATION ${CMAKE_INSTALL_LIBDIR}/cmake/Kepler
    COMPONENT dev)


# -----------------------------------------------------------------------------
# Kepler Player
# -----------------------------------------------------------------------------
file(GLOB_RECURSE KEPLER_PLAYER_CPP_FILES 
    "${CMAKE_CURRENT_SOURCE_DIR}/src/KeplerPlayer/*.cpp")
file(GLOB_RECURSE KEPLER_PLAYER_H_FILES 
    "${CMAKE_CURRENT_SOURCE_DIR}/src/KeplerPlayer/*.h")


# -----------------------------------------------------------------------------
# Samples
# -----------------------------------------------------------------------------
option(BUILD_SAMPLES "Build Samples (need the Engine to be already built once)" OFF)
if(${BUILD_SAMPLES})
    set(SAMPLES_DIR "${CMAKE_SOURCE_DIR}/samples")
    add_subdirectory(${SAMPLES_DIR})
endif()