# -----------------------------------------------------------------------------
# CMake Version
# -----------------------------------------------------------------------------
cmake_minimum_required(VERSION 3.15)

# -----------------------------------------------------------------------------
# Project Description (Engine)
# -----------------------------------------------------------------------------
project(Kepler 
    VERSION 2020.1.1
    DESCRIPTION "Vulkan based rendering engine"
    HOMEPAGE_URL "https://github.com/jbltx/kepler"
    LANGUAGES CXX)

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
    set_source_files_properties(${MoltenVK_LIBRARY}
        PROPERTIES MACOSX_PACKAGE_LOCATION "Frameworks")
    set(Vulkan_ICD_FILES "${CMAKE_SOURCE_DIR}/resources/vulkan/icd.d/MoltenVK_icd.json")  
    set_source_files_properties(${Vulkan_ICD_FILES}
        PROPERTIES MACOSX_PACKAGE_LOCATION "Resources/vulkan/icd.d")
endif()

# -----------------------------------------------------------------------------
# Final Product Description (Game)
# -----------------------------------------------------------------------------
set(PRODUCT_NAME "Sample App")
set(PRODUCT_TARGET_NAME "SampleApp")
set(PRODUCT_VERSION_MAJOR 0)
set(PRODUCT_VERSION_MINOR 1)
set(PRODUCT_VERSION_PATCH 0)
set(PRODUCT_VERSION_REVISION 0 CACHE STRING "The build revision number")
set(PRODUCT_VERSION "${PRODUCT_VERSION_MAJOR}.${PRODUCT_VERSION_MINOR}.${PRODUCT_VERSION_PATCH}.${PRODUCT_VERSION_REVISION}")
set(PRODUCT_ICON "Kepler")
set(PRODUCT_COMMENT "None")
set(PRODUCT_COMPANY_NAME "ACME")
set(PRODUCT_COMPANY_COPYRIGHT "� 2020 ${PRODUCT_COMPANY_NAME}")
set(PRODUCT_FILE_DESCRIPTION "Sample app made with Kepler Engine")
set(PRODUCT_ORIGINAL_FILENAME "${PRODUCT_NAME}${CMAKE_EXECUTABLE_SUFFIX}")
set(PRODUCT_BUNDLE "com.jbltx.${PRODUCT_TARGET_NAME}")
configure_file("${CMAKE_SOURCE_DIR}/cmake/AppInfo.h.in" ${CMAKE_CURRENT_BINARY_DIR}/AppInfo.h)

# -----------------------------------------------------------------------------
# Gathering files
# -----------------------------------------------------------------------------
set(PRODUCT_CPP_FILES
    main.cpp)
set(PRODUCT_H_FILES
    "")
if(APPLE)
    set(PRODUCT_ICNS_FILE "${CMAKE_SOURCE_DIR}/resources/Kepler.icns") 
    set_source_files_properties(${PRODUCT_ICNS_FILE}
        PROPERTIES MACOSX_PACKAGE_LOCATION "Resources")
elseif(WIN32)
    set(PRODUCT_RC_FILE "${CMAKE_SOURCE_DIR}/resources/Kepler.rc")
endif()
set(PRODUCT_SOURCES
    ${PRODUCT_CPP_FILES}
    ${PRODUCT_H_FILES}
    ${MoltenVK_LIBRARY}
    ${Vulkan_ICD_FILES}
    ${PRODUCT_ICNS_FILE}
    ${PRODUCT_RC_FILE}
)

# -----------------------------------------------------------------------------
# Executable Definition (Game)
# -----------------------------------------------------------------------------
if(APPLE)
    add_executable(${PRODUCT_TARGET_NAME} MACOSX_BUNDLE ${PRODUCT_SOURCES})
elseif(WIN32)
    add_executable(${PRODUCT_TARGET_NAME} WIN32 ${PRODUCT_SOURCES})
else()
    add_executable(${PRODUCT_TARGET_NAME} ${PRODUCT_SOURCES})
endif()
target_link_libraries(${PRODUCT_TARGET_NAME}
    Vulkan::Vulkan
    SDL2::SDL2
    SDL2::SDL2main)
target_include_directories(${PRODUCT_TARGET_NAME}
    PRIVATE ${CMAKE_CURRENT_BINARY_DIR})
if(APPLE)
    set_target_properties(${PRODUCT_TARGET_NAME}
        PROPERTIES MACOSX_BUNDLE_INFO_PLIST "${CMAKE_SOURCE_DIR}/cmake/MacOSXBundleInfo.plist.in"
        MACOSX_BUNDLE_BUNDLE_NAME "${PRODUCT_NAME}" 
        MACOSX_BUNDLE_DISPLAY_NAME "${PRODUCT_NAME}"
        MACOSX_BUNDLE_BUNDLE_VERSION "${PRODUCT_VERSION}"
        MACOSX_BUNDLE_COPYRIGHT "${PRODUCT_COMPANY_COPYRIGHT}"
        MACOSX_BUNDLE_GUI_IDENTIFIER "${PRODUCT_BUNDLE}"
        MACOSX_BUNDLE_ICON_FILE "${PRODUCT_ICON}"
        MACOSX_BUNDLE_INFO_STRING "${PRODUCT_FILE_DESCRIPTION}"
        MACOSX_BUNDLE_LONG_VERSION_STRING "${PRODUCT_NAME} v${PRODUCT_VERSION}"
        MACOSX_BUNDLE_SHORT_VERSION_STRING "v${PRODUCT_VERSION}"
        INSTALL_RPATH_USE_LINK_PATH TRUE
    )
endif()

# -----------------------------------------------------------------------------
# Installation Definition (Game)
# -----------------------------------------------------------------------------
set(PRODUCT_DESTINATION_DIR "${CMAKE_SOURCE_DIR}/bin/${PRODUCT_NAME}")
if (APPLE)
    set(EXTERNAL_LIBS_DIRS "$ENV{SDL2_DIR}/.." "$ENV{VULKAN_SDK}/lib")
    install(TARGETS ${PRODUCT_TARGET_NAME} BUNDLE DESTINATION ${PRODUCT_DESTINATION_DIR})
    INSTALL(CODE "
        include(BundleUtilities)
        fixup_bundle(\"$<TARGET_FILE:${PRODUCT_TARGET_NAME}>\"   \"\"   \"${EXTERNAL_LIBS_DIRS}\")
        " COMPONENT Runtime)
else()    
    install(TARGETS ${PRODUCT_TARGET_NAME} RUNTIME DESTINATION ${PRODUCT_DESTINATION_DIR})
    if(WIN32)
        install(FILES $<TARGET_FILE:SDL2::SDL2> DESTINATION ${PRODUCT_DESTINATION_DIR})
    endif()
endif()