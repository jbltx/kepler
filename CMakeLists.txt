# -----------------------------------------------------------------------------
# CMake Related
# -----------------------------------------------------------------------------
cmake_minimum_required(VERSION 3.13)
list(APPEND CMAKE_MODULE_PATH "${CMAKE_CURRENT_LIST_DIR}/CMakeModules")
set_property(GLOBAL PROPERTY USE_FOLDERS ON)
cmake_policy(SET CMP0087 NEW)
include(JSONParser)
include(GenerateExportHeader)
set(THIRDPARTY_DIR "${CMAKE_SOURCE_DIR}/thirdParty")

if(!ANDROID)
set(CMAKE_DEBUG_POSTFIX d)
endif()

if (ANDROID)
    set(PLATFORM android)
elseif (APPLE)
    set(PLATFORM mac)
elseif(WIN32)
    set(PLATFORM windows)
else()
    set(PLATFORM linux)
endif()

set(THIRDPARTY_INSTALL_DIR "${THIRDPARTY_DIR}/install/${PLATFORM}")
if (ANDROID)
    set(THIRDPARTY_INSTALL_DIR "${THIRDPARTY_INSTALL_DIR}/${ANDROID_ABI}")
    message("Third party folder: ${THIRDPARTY_INSTALL_DIR}")
endif()

if(APPLE)
    set(CMAKE_XCODE_GENERATE_SCHEME 1)
	if(DEFINED ENV{VULKAN_SDK})
		set(CMAKE_XCODE_SCHEME_ENVIRONMENT
			"VK_LAYER_PATH=$ENV{VULKAN_SDK}/share/vulkan/explicit_layer.d"
			"VK_ICD_FILENAMES=$ENV{VULKAN_SDK}/share/vulkan/icd.d/MoltenVK_icd.json"
			"SDL_VULKAN_LIBRARY=$ENV{VULKAN_SDK}/lib/libvulkan.1.dylib")
	endif()
endif()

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
set(SDL2_DIR "${THIRDPARTY_INSTALL_DIR}/lib/cmake/SDL2")
find_package(SDL2 REQUIRED)
set(volk_DIR "${THIRDPARTY_INSTALL_DIR}/lib/cmake/volk")
find_package(volk CONFIG REQUIRED)
set(glm_DIR "${THIRDPARTY_INSTALL_DIR}/lib/cmake/glm")
find_package(glm REQUIRED)
find_library(VMA_LIBRARY 
    VulkanMemoryAllocator 
    PATHS "${THIRDPARTY_INSTALL_DIR}/lib"
    REQUIRED)
if(APPLE)
    find_library(MoltenVK_LIBRARY 
        MoltenVK 
        PATHS "$ENV{VULKAN_SDK}/lib"
    )
    mark_as_advanced(MoltenVK_LIBRARY)
    set(Vulkan_ICD_FILES "${CMAKE_SOURCE_DIR}/resources/vulkan/icd.d/MoltenVK_icd.json")
endif()
include_directories(
    ${THIRDPARTY_INSTALL_DIR}/include
    ${CMAKE_SOURCE_DIR}/include)
link_directories(${THIRDPARTY_INSTALL_DIR}/lib)

if (ANDROID)
    # find_library(ANDROID_C_LIBRARY NAMES libc.so c)  # No need explicit link
    find_library(ANDROID_DL_LIBRARY NAMES libdl.so dl) # Explicit link if using dlopen()
    find_library(ANDROID_LOG_LIBRARY log)              # Logging library
    find_library(ANDROID_LIBRARY_LIBRARY android)      # Trace
    find_library(ANDROID_ZLIB_LIBRARY NAMES libz.so z) # ZLib compression
    find_library(ANDROID_VULKAN_LIBRARY vulkan)        # Vulkan compression
    list(APPEND EXTRA_LIBS ${ANDROID_DL_LIBRARY} ${ANDROID_LOG_LIBRARY} ${ANDROID_LIBRARY_LIBRARY})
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
    "${CMAKE_CURRENT_SOURCE_DIR}/include/KeplerEngine/*.h"
    "${CMAKE_CURRENT_SOURCE_DIR}/include/KeplerEngine/*.hpp")
source_group(TREE "${KeplerEngine_DIR}" PREFIX "Private Headers" FILES ${KEPLER_ENGINE_H_FILES})
source_group(TREE "${KeplerEngine_DIR}" PREFIX "Source Files" FILES ${KEPLER_ENGINE_CPP_FILES})
source_group(TREE "${CMAKE_CURRENT_SOURCE_DIR}/include/KeplerEngine" PREFIX "Public Headers" FILES ${KEPLER_ENGINE_INCLUDE_FILES})

add_library(Engine SHARED
    ${KEPLER_ENGINE_CPP_FILES}
    ${KEPLER_ENGINE_INCLUDE_FILES}
    ${KEPLER_ENGINE_H_FILES})
add_library(Kepler::Engine ALIAS Engine)
set_target_properties(Engine PROPERTIES 
    FOLDER Kepler
    OUTPUT_NAME KeplerEngine)
target_include_directories(Engine 
    PUBLIC
        $<INSTALL_INTERFACE:include>    
        $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    PRIVATE
        ${KeplerEngine_DIR}
)
target_link_libraries(Engine
    #Vulkan::Vulkan
    glm::glm
    SDL2::SDL2
    volk::volk
    ${VMA_LIBRARY}
    ${EXTRA_LIBS})

include(GNUInstallDirs)

generate_export_header(Engine
    EXPORT_FILE_NAME "${CMAKE_CURRENT_SOURCE_DIR}/include/KeplerEngine/KeplerEngine_export.h"
    PREFIX_NAME KEPLER_)
install(TARGETS Engine
    EXPORT kepler-targets
    LIBRARY DESTINATION ${CMAKE_INSTALL_LIBDIR}
    ARCHIVE DESTINATION ${CMAKE_INSTALL_LIBDIR}
    RUNTIME DESTINATION ${CMAKE_INSTALL_BINDIR} 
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
    "${CMAKE_CURRENT_SOURCE_DIR}/resources/KeplerConfig.cmake"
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
option(BUILD_SAMPLES "Build Samples" OFF)
if(${BUILD_SAMPLES})
    set(SAMPLES_DIR "${CMAKE_SOURCE_DIR}/samples")
    add_subdirectory(${SAMPLES_DIR})
endif()

# -----------------------------------------------------------------------------
# Tests
# -----------------------------------------------------------------------------
set(TESTS_DIR "${CMAKE_SOURCE_DIR}/test")
option(BUILD_TESTING "Build Tests" OFF)
if(${BUILD_TESTING})
    add_subdirectory(${TESTS_DIR})
endif()
