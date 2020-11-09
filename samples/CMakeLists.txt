file(GLOB SAMPLE_DIRS
    LIST_DIRECTORIES true
    "${CMAKE_CURRENT_SOURCE_DIR}/*")

foreach(SAMPLE_DIR ${SAMPLE_DIRS})

    if(IS_DIRECTORY ${SAMPLE_DIR})

        # -----------------------------------------------------------------------------
        # Handle subdirectory
        # -----------------------------------------------------------------------------
        get_filename_component(SAMPLE_DIRNAME ${SAMPLE_DIR} NAME)
        message(STATUS "Creating target for sample ${SAMPLE_DIRNAME}")

        # -----------------------------------------------------------------------------
        # Parse JSON file of the project
        # -----------------------------------------------------------------------------
        file(READ "${SAMPLE_DIR}/${SAMPLE_DIRNAME}.kproject" SAMPLE_PROJECT_STR)
        sbeParseJson(PRODUCT_PROJECT_JSON SAMPLE_PROJECT_STR)

        # -----------------------------------------------------------------------------
        # Final Product Description (Game)
        # -----------------------------------------------------------------------------
        set(PRODUCT_NAME "${PRODUCT_PROJECT_JSON.productName}")
        set(PRODUCT_TARGET_NAME "${SAMPLE_DIRNAME}")
        set(PRODUCT_VERSION_MAJOR ${PRODUCT_PROJECT_JSON.productVersionMajor})
        set(PRODUCT_VERSION_MINOR ${PRODUCT_PROJECT_JSON.productVersionMinor})
        set(PRODUCT_VERSION_PATCH ${PRODUCT_PROJECT_JSON.productVersionPatch})
        set(PRODUCT_VERSION_REVISION ${PRODUCT_PROJECT_JSON.productVersionRevision})
        set(PRODUCT_VERSION "${PRODUCT_VERSION_MAJOR}.${PRODUCT_VERSION_MINOR}.${PRODUCT_VERSION_PATCH}.${PRODUCT_VERSION_REVISION}")
        set(PRODUCT_ICON "${PRODUCT_PROJECT_JSON.icon}")
        set(PRODUCT_ICON_ABSOLUTE_ICO "${SAMPLE_DIR}/${PRODUCT_ICON}.ico")
        set(PRODUCT_COMMENT "${PRODUCT_PROJECT_JSON.comment}")
        set(PRODUCT_COMPANY_NAME "${PRODUCT_PROJECT_JSON.companyName}")
        set(PRODUCT_COMPANY_COPYRIGHT "${PRODUCT_PROJECT_JSON.companyCopyright}")
        set(PRODUCT_FILE_DESCRIPTION "${PRODUCT_PROJECT_JSON.description}")
        set(PRODUCT_ORIGINAL_FILENAME "${PRODUCT_NAME}${CMAKE_EXECUTABLE_SUFFIX}")
        set(PRODUCT_BUNDLE "${PRODUCT_PROJECT_JSON.bundleId}")
        configure_file("${CMAKE_SOURCE_DIR}/resources/AppInfo.h.in" ${CMAKE_CURRENT_BINARY_DIR}/AppInfo.h)

        # -----------------------------------------------------------------------------
        # Retrieve the Engine
        # -----------------------------------------------------------------------------
        # find_package(Kepler)

        # -----------------------------------------------------------------------------
        # Gathering files
        # -----------------------------------------------------------------------------
        file(GLOB_RECURSE PRODUCT_CPP_FILES
            ${SAMPLE_DIR}/code/*.cpp)
        file(GLOB_RECURSE PRODUCT_H_FILES
            ${SAMPLE_DIR}/code/*.h)
        if(APPLE)
            set(PRODUCT_ICNS_FILE "${SAMPLE_DIR}/${PRODUCT_ICON}.icns")
            set_source_files_properties(${PRODUCT_ICNS_FILE}
                PROPERTIES MACOSX_PACKAGE_LOCATION "Resources")
            source_group("Resources" FILES ${PRODUCT_ICNS_FILE})
        elseif(WIN32)
            set(PRODUCT_RC_FILE "${CMAKE_SOURCE_DIR}/resources/AppInfo.rc")
            source_group("Resources" FILES ${PRODUCT_RC_FILE})
        endif()
        set_source_files_properties(${MoltenVK_LIBRARY}
            PROPERTIES MACOSX_PACKAGE_LOCATION "Frameworks")
        set_source_files_properties(${Vulkan_ICD_FILES}
            PROPERTIES MACOSX_PACKAGE_LOCATION "Resources/vulkan/icd.d")
        source_group(TREE "${CMAKE_SOURCE_DIR}/resources" PREFIX "Resources" FILES ${Vulkan_ICD_FILES})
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
        elseif(ANDROID)
            add_library(${PRODUCT_TARGET_NAME} SHARED ${PRODUCT_SOURCES})
        else()
            add_executable(${PRODUCT_TARGET_NAME} ${PRODUCT_SOURCES})
        endif()
        target_link_libraries(${PRODUCT_TARGET_NAME}
            Engine
            glm::glm
            #SDL2::SDL2main
        )
        target_include_directories(${PRODUCT_TARGET_NAME}
            PRIVATE ${CMAKE_CURRENT_BINARY_DIR})
        set_target_properties(${PRODUCT_TARGET_NAME}
            PROPERTIES LINKER_LANGUAGE CXX #can be removed now
            RUNTIME_OUTPUT_NAME "${PRODUCT_NAME}"
            FOLDER "Samples")
        if(APPLE)
            set_target_properties(${PRODUCT_TARGET_NAME}
                PROPERTIES MACOSX_BUNDLE_INFO_PLIST "${CMAKE_SOURCE_DIR}/resources/MacOSXBundleInfo.plist.in"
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
                XCODE_SCHEME_ENVIRONMENT "${CMAKE_XCODE_SCHEME_ENVIRONMENT}"
            )
        elseif(WIN32)
            set(win32_runtime_directories $<TARGET_FILE_DIR:Engine> "${THIRDPARTY_INSTALL_DIR}/bin")
            set_target_properties(${PRODUCT_TARGET_NAME}
                PROPERTIES VS_DEBUGGER_ENVIRONMENT "PATH=%PATH%;$<JOIN:${win32_runtime_directories},;>;$(LocalDebuggerEnvironment)")
        endif()

        # -----------------------------------------------------------------------------
        # Post Build
        # -----------------------------------------------------------------------------

        # if(WIN32)
        #     add_custom_command(
        #         TARGET ${PRODUCT_TARGET_NAME} POST_BUILD
        #         COMMAND ${CMAKE_COMMAND} -E copy_directory $<TARGET_FILE_DIR:Engine> $<TARGET_FILE_DIR:${PRODUCT_TARGET_NAME}>
        #         COMMAND ${CMAKE_COMMAND} -E copy_directory $<TARGET_FILE_DIR:SDL2::SDL2> $<TARGET_FILE_DIR:${PRODUCT_TARGET_NAME}>)
        # endif()

        # -----------------------------------------------------------------------------
        # Installation Definition (Game)
        # -----------------------------------------------------------------------------
        set(PRODUCT_DESTINATION_DIR "${CMAKE_INSTALL_PREFIX}/bin")
        install(DIRECTORY "${THIRDPARTY_INSTALL_DIR}/bin" "${THIRDPARTY_INSTALL_DIR}/include" "${THIRDPARTY_INSTALL_DIR}/lib" DESTINATION "${CMAKE_INSTALL_PREFIX}/")
        if (APPLE)
            set(EXTERNAL_LIBS_DIRS "$ENV{SDL2_DIR}/.." "$ENV{VULKAN_SDK}/lib")
            install(TARGETS ${PRODUCT_TARGET_NAME} BUNDLE DESTINATION ${PRODUCT_DESTINATION_DIR})
            INSTALL(CODE "
                include(BundleUtilities)
                fixup_bundle(\"$<TARGET_FILE:${PRODUCT_TARGET_NAME}>\"   \"\"   \"${EXTERNAL_LIBS_DIRS}\")
                " COMPONENT Runtime)
        else()
            install(TARGETS ${PRODUCT_TARGET_NAME} RUNTIME DESTINATION ${PRODUCT_DESTINATION_DIR})
        endif()

    endif()

endforeach()
