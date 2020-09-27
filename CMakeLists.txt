# -----------------------------------------------------------------------------
# CMake Related
# -----------------------------------------------------------------------------
cmake_minimum_required(VERSION 3.15)
list(APPEND CMAKE_MODULE_PATH "${CMAKE_CURRENT_LIST_DIR}/cmake")
include(JSONParser)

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

set(SAMPLES_DIR "${CMAKE_SOURCE_DIR}/samples")
add_subdirectory(${SAMPLES_DIR})
