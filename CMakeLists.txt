cmake_minimum_required(VERSION 3.15)


project(Kepler 
    VERSION 2020.1.1
    DESCRIPTION "Vulkan based rendering engine"
    HOMEPAGE_URL "https://github.com/jbltx/kepler"
    LANGUAGES CXX)
set(CMAKE_CXX_STANDARD 17)

find_package(Vulkan REQUIRED)
find_package(SDL2 REQUIRED)

if(APPLE)
    find_library(MoltenVK_LIBRARY 
        MoltenVK 
        PATHS "$ENV{VULKAN_SDK}/lib"
    )
    set_source_files_properties(${MoltenVK_LIBRARY}
        PROPERTIES MACOSX_PACKAGE_LOCATION Frameworks)
    set(Vulkan_ICD_FILES "${CMAKE_SOURCE_DIR}/resources/vulkan/icd.d/MoltenVK_icd.json")  
    set_source_files_properties(${Vulkan_ICD_FILES}
        PROPERTIES MACOSX_PACKAGE_LOCATION "Resources/vulkan/icd.d")
    set(kepler_icns "${CMAKE_SOURCE_DIR}/resources/KeplerIcon.icns") 
    set_source_files_properties(${kepler_icns}
        PROPERTIES MACOSX_PACKAGE_LOCATION "Resources")
endif()


set(kepler_sources
    main.cpp)

set(sample_name SprayPaint)
add_executable(${sample_name} MACOSX_BUNDLE
    ${kepler_sources}
    ${MoltenVK_LIBRARY}
    ${Vulkan_ICD_FILES}
    ${kepler_icns})
target_link_libraries(${sample_name}
    Vulkan::Vulkan
    SDL2::SDL2
    SDL2::SDL2main)

if (APPLE)
    set_target_properties(${sample_name}
        PROPERTIES MACOSX_BUNDLE_INFO_PLIST "${CMAKE_SOURCE_DIR}/cmake/MacOSXBundleInfo.plist.in"
        MACOSX_BUNDLE_BUNDLE_NAME "${PROJECT_NAME}" 
        MACOSX_BUNDLE_DISPLAY_NAME "${PROJECT_NAME}"
        MACOSX_BUNDLE_BUNDLE_VERSION "${PROJECT_VERSION}"
        MACOSX_BUNDLE_COPYRIGHT "2020, Mickael Bonfill"
        MACOSX_BUNDLE_GUI_IDENTIFIER "com.jbltx.${PROJECT_NAME}"
        MACOSX_BUNDLE_ICON_FILE "${PROJECT_NAME}Icon"
        MACOSX_BUNDLE_INFO_STRING "${PROJECT_NAME} - ${PROJECT_DESCRIPTION}"
        MACOSX_BUNDLE_LONG_VERSION_STRING "${PROJECT_NAME} v${PROJECT_VERSION}"
        MACOSX_BUNDLE_SHORT_VERSION_STRING "v${PROJECT_VERSION}"
    )
    set(TARGETPATH $<TARGET_FILE:${sample_name}>)
    set(DIRS "$ENV{SDL2_DIR}/.." "$ENV{VULKAN_SDK}/lib")
    set_target_properties(${sample_name} PROPERTIES INSTALL_RPATH_USE_LINK_PATH TRUE)
    install(TARGETS ${sample_name} BUNDLE DESTINATION ${CMAKE_SOURCE_DIR}/bin)
    INSTALL(CODE "
        include(BundleUtilities)
        fixup_bundle(\"${TARGETPATH}\"   \"\"   \"${DIRS}\")
        " COMPONENT Runtime)

endif()